// C22 D4 · 统一退出意图命令：窗口关闭与 ⌘Q 共用后端状态机。
use super::*;
use lumicraft_service::exit_flow::{ExitChoice, ExitKind};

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
    let parsed = match choice.as_str() {
        "wait" => ExitChoice::Wait,
        "stop" => ExitChoice::Stop,
        "stay" => ExitChoice::Stay,
        _ => return Err("exit.choice_invalid".to_string()),
    };
    let mut verdict = state.service.choose_exit(generation, parsed.as_str());
    // 停止选择：按权威批 ID 发一次停止，原任务身份不再领后续项。
    if parsed == ExitChoice::Stop {
        if let Some(id) = verdict.active_task.or_else(|| active_export(&state)) {
            state.service.export_stop(id);
        }
        verdict = state.service.exit_verdict();
    }
    Ok(serde_json::to_value(verdict).unwrap_or(serde_json::Value::Null))
}

/// 任务落定后推进保存门。
#[tauri::command]
pub fn prod_exit_tasks_settled(
    state: State<'_, ProdState>,
    generation: u64,
) -> Result<serde_json::Value, String> {
    let verdict = state.service.exit_tasks_settled(generation);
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
pub fn prod_exit_perform(
    app: tauri::AppHandle,
    state: State<'_, ProdState>,
    generation: u64,
) -> Result<serde_json::Value, String> {
    use tauri::Manager;
    let verdict = state.service.grant_exit(generation);
    if verdict.status != "granted" {
        return Err("exit.not_finalizing".to_string());
    }
    // 只有工作区锁实际释放才回入原生终结；仍有持有者或清理失败不当成功。
    if let Err(error) = state.service.close_archive() {
        return Err(error.stable_code());
    }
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
