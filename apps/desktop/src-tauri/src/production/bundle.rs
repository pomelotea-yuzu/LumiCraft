// V3-26 · 完整备份目录包与资源迁移命令。
// 原生目录选择由前端发起，Rust 只收路径并做归集／校验／发布／恢复。
use super::*;

/// 生成已提交档库快照的依赖清单预览（创建页展示"将带走哪些编辑与素材"）。
#[tauri::command]
pub fn prod_bundle_inventory(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    let inventory = state
        .service
        .bundle_inventory()
        .map_err(|e| state.fail(e))?;
    let mut by_kind = std::collections::BTreeMap::new();
    for dep in &inventory.manifest.dependencies {
        *by_kind
            .entry(dep.kind.as_str().to_string())
            .or_insert(0usize) += 1;
    }
    Ok(json!({
        "snapshotDigest": inventory.snapshot_digest,
        "snapshotBytes": inventory.snapshot_bytes,
        "dbVersion": inventory.db_version,
        "dependencyCount": inventory.manifest.dependencies.len(),
        "byKind": by_kind,
        "schema": inventory.manifest.schema,
    }))
}

/// 发布完整备份目录包。目标目录由前端经原生面板选定（尚不存在）。
#[tauri::command]
#[allow(non_snake_case, reason = "Tauri 命令参数沿用前端 camelCase 调用口径")]
pub fn prod_bundle_publish(
    state: State<'_, ProdState>,
    path: String,
    includeOriginals: bool,
    preferences: Option<serde_json::Map<String, serde_json::Value>>,
) -> Result<serde_json::Value, String> {
    let prefs: std::collections::BTreeMap<String, String> = preferences
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(k, v)| v.as_str().map(|s| (k, s.to_string())))
        .collect();
    let published = state
        .service
        .bundle_publish(&PathBuf::from(&path), includeOriginals, &prefs)
        .map_err(|e| state.fail(e))?;
    Ok(json!({
        "path": published.path.to_string_lossy().to_string(),
        "format": published.manifest.format,
        "payloadCount": published.manifest.payload.len(),
        "externalCount": published.manifest.external.len(),
        "missingCount": published.manifest.missing.len(),
        "hasPreferences": published.manifest.has_preferences,
    }))
}

/// 目录包预检：只产生展示摘要与一次性票，不切换档库。
#[tauri::command]
pub fn prod_bundle_precheck(
    state: State<'_, ProdState>,
    path: String,
) -> Result<serde_json::Value, String> {
    let candidate = state
        .service
        .bundle_precheck(&PathBuf::from(&path))
        .map_err(|e| state.fail(e))?;
    let text = lumicraft_service::backup::bundle::restore::candidate_to_json(&candidate)
        .map_err(|e| state.fail(ServiceError::from(e)))?;
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

/// 确认完整备份恢复：消费已验票 → 可回退整库切换。成功需重启应用。
#[tauri::command]
pub fn prod_bundle_confirm(
    state: State<'_, ProdState>,
    ticket: String,
    digest: String,
) -> Result<serde_json::Value, String> {
    state
        .service
        .bundle_confirm(&ticket, &digest)
        .map_err(|e| state.fail(e))?;
    Ok(json!({ "restartRequired": true }))
}

/// 取消候选：使票失效并清理私有暂存。
#[tauri::command]
pub fn prod_bundle_cancel(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    state.service.bundle_cancel();
    Ok(json!({ "cancelled": true }))
}

/// 默认目录包名（用户可在原生保存面板改）。
#[tauri::command]
pub fn prod_bundle_default_name() -> serde_json::Value {
    use std::time::{SystemTime, UNIX_EPOCH};
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    json!({ "name": format!("lumicraft-full-backup-{stamp}") })
}
