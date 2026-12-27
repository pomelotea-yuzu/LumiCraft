//! V4-16 · 取样修复服务命令：有界找源、旧双层保护迁移与旧圆点原位转换。
use super::*;

/// 为所选修复或待处理笔迹找源（同一份修复前工作图）。
#[tauri::command]
pub async fn prod_repair_find_source(
    state: State<'_, ProdState>,
    req: lumicraft_service::sampled_repair::RepairSourceRequest,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(Some(req.activation))
        .map_err(|e| state.fail(e))?;
    let service = std::sync::Arc::clone(&state.service);
    let joined = tauri::async_runtime::spawn_blocking(move || service.find_repair_source(&req))
        .await
        .map_err(|e| format!("repair.find_source.join: {e}"))?;
    let suggestion = joined.map_err(|e| state.fail(e))?;
    serde_json::to_value(suggestion).map_err(|e| format!("repair.find_source: {e}"))
}

/// 把旧双层保护的合成有效权重冻结为底覆盖（迁入新解释前）。
#[tauri::command]
pub async fn prod_repair_bake_protection(
    state: State<'_, ProdState>,
    req: lumicraft_service::sampled_repair::RepairProtectionBakeRequest,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(Some(req.activation))
        .map_err(|e| state.fail(e))?;
    let service = std::sync::Arc::clone(&state.service);
    let joined = tauri::async_runtime::spawn_blocking(move || service.bake_repair_protection(&req))
        .await
        .map_err(|e| format!("repair.bake_protection.join: {e}"))?;
    let cover = joined.map_err(|e| state.fail(e))?;
    serde_json::to_value(cover).map_err(|e| format!("repair.bake_protection: {e}"))
}

/// 旧圆点主动换源：按 ID 原位转换并一步确认。
#[tauri::command]
pub async fn prod_repair_convert_legacy_source(
    state: State<'_, ProdState>,
    req: lumicraft_service::sampled_repair::LegacyRepairConvertRequest,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(Some(req.activation))
        .map_err(|e| state.fail(e))?;
    let service = std::sync::Arc::clone(&state.service);
    let joined =
        tauri::async_runtime::spawn_blocking(move || service.convert_legacy_repair_source(&req))
            .await
            .map_err(|e| format!("repair.convert_legacy.join: {e}"))?;
    let wire = joined.map_err(|e| state.fail(e))?;
    serde_json::to_value(wire).map_err(|e| format!("repair.convert_legacy: {e}"))
}
