// V3-26 · 完整备份目录包与资源迁移命令。
// 原生目录选择由前端发起，Rust 只收路径并做归集／校验／发布／恢复。
use super::*;

/// 生成已提交档库快照的依赖清单预览（创建页展示"将带走哪些编辑与素材"）。
#[tauri::command]
pub fn prod_bundle_inventory(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    let summary = state
        .service
        .bundle_inventory()
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(summary).map_err(|_| "bundle.serialize".to_string())
}

/// V4-03：绑定本次快照的创建预检（目标卷、空间估算、原片选项与缺件）。
#[tauri::command]
#[allow(non_snake_case, reason = "Tauri 命令参数沿用前端 camelCase 调用口径")]
pub fn prod_bundle_create_preflight(
    state: State<'_, ProdState>,
    path: String,
    includeOriginals: bool,
) -> Result<serde_json::Value, String> {
    let preflight = state
        .service
        .bundle_create_preflight(&PathBuf::from(&path), includeOriginals)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(preflight).map_err(|_| "bundle.serialize".to_string())
}

/// V4-03：重开后核对完整包发布的待补回执记录。
#[tauri::command]
pub fn prod_bundle_reconcile_creations(
    state: State<'_, ProdState>,
) -> Result<serde_json::Value, String> {
    let records = state
        .service
        .bundle_reconcile_creations()
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(records).map_err(|_| "bundle.serialize".to_string())
}

/// V4-21/任务14：从恢复预检独立应用选定组的偏好（不触碰档库与队列）。
#[tauri::command]
pub fn prod_bundle_preferences_apply(
    state: State<'_, ProdState>,
    ticket: String,
    prefs_digest: String,
    groups: Vec<String>,
) -> Result<serde_json::Value, String> {
    let view = state
        .service
        .bundle_preferences_apply(&ticket, &prefs_digest, &groups)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(view).map_err(|_| "bundle.prefs_apply_serialize".to_string())
}

/// V4-21/任务14：取消或回退待应用偏好候选。
#[tauri::command]
pub fn prod_bundle_preferences_cancel(
    state: State<'_, ProdState>,
    ticket: String,
) -> Result<serde_json::Value, String> {
    let view = state
        .service
        .bundle_preferences_cancel(&ticket)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(view).map_err(|_| "bundle.prefs_cancel_serialize".to_string())
}

/// V4-21/任务13：按选定偏好组从持久快照携带偏好并发布完整备份目录包。
#[tauri::command]
#[allow(non_snake_case, reason = "Tauri 命令参数沿用前端 camelCase 调用口径")]
pub fn prod_bundle_publish_with_groups(
    state: State<'_, ProdState>,
    path: String,
    includeOriginals: bool,
    groups: Vec<String>,
) -> Result<serde_json::Value, String> {
    let published = state
        .service
        .bundle_publish_with_groups(&PathBuf::from(&path), includeOriginals, &groups)
        .map_err(|e| state.fail(e))?;
    Ok(json!({
        "path": published.path.to_string_lossy().to_string(),
        "format": published.manifest.format,
        "hasPreferences": published.manifest.has_preferences,
        "preferencesDigest": published.manifest.preferences_digest,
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

/// 确认完整备份恢复：消费已验票 → 原片/素材无覆盖发布 → 重绑定 → 可回退整库切换。
/// 携带原片时 `originalsDir` 为用户选定的 Finder 目录；成功需重启应用。
#[tauri::command]
pub fn prod_bundle_confirm(
    state: State<'_, ProdState>,
    ticket: String,
    digest: String,
    originals_dir: Option<String>,
) -> Result<serde_json::Value, String> {
    let outcome = state
        .service
        .bundle_confirm_at(&ticket, &digest, originals_dir.as_deref().map(Path::new))
        .map_err(|e| state.fail(e))?;
    Ok(json!({
        "restartRequired": true,
        "opId": outcome.op_id,
        "publishedFiles": outcome.published_files,
        "reusedFiles": outcome.reused_files,
        "reboundRows": outcome.rebound_rows,
        "migrationBatches": outcome.migration_batches,
    }))
}

/// 恢复后的冻结队列迁移暂停状态（逐批逐行核对结果）。
#[tauri::command]
pub fn prod_bundle_migration_status(
    state: State<'_, ProdState>,
) -> Result<serde_json::Value, String> {
    let status = state
        .service
        .bundle_migration_status()
        .map_err(|e| state.fail(e))?;
    match status {
        Some(state_value) => {
            serde_json::to_value(state_value).map_err(|_| "migration.serialize".to_string())
        }
        None => Ok(serde_json::Value::Null),
    }
}

/// V4-02：只读核对迁移批次的旧发布证据（匹配成片补记，不写旧目录）。
#[tauri::command]
pub fn prod_bundle_migration_reconcile(
    state: State<'_, ProdState>,
    queue_kind: String,
    batch_id: String,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let state_value = state
        .service
        .bundle_migration_reconcile(&queue_kind, &batch_id)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(state_value).map_err(|_| "migration.serialize".to_string())
}

/// V4-02：核对迁移队列冻结输入（原片/修订/素材/字形），逐行阻断缺件并保留其余可续。
#[tauri::command]
pub fn prod_bundle_migration_verify_inputs(
    state: State<'_, ProdState>,
    queue_kind: String,
    batch_id: String,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let state_value = state
        .service
        .bundle_migration_verify_inputs(&queue_kind, &batch_id)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(state_value).map_err(|_| "migration.serialize".to_string())
}

/// V4-02：为待核对且输入齐备的行生成「另存一份」计划（只读）。
#[tauri::command]
pub fn prod_bundle_migration_save_as_plan(
    state: State<'_, ProdState>,
    queue_kind: String,
    batch_id: String,
    row_id: String,
    target_dir: String,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let plan = state
        .service
        .bundle_migration_save_as_plan(&queue_kind, &batch_id, &row_id, Path::new(&target_dir))
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(plan).map_err(|_| "migration.serialize".to_string())
}

/// V4-02：确认待核对行的「另存一份」计划并保留旧尝试事实。
#[tauri::command]
pub fn prod_bundle_migration_save_as_confirm(
    state: State<'_, ProdState>,
    queue_kind: String,
    batch_id: String,
    row_id: String,
    target_dir: String,
    plan_digest: String,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let outcome = state
        .service
        .bundle_migration_save_as_confirm(
            &queue_kind,
            &batch_id,
            &row_id,
            Path::new(&target_dir),
            &plan_digest,
        )
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(outcome).map_err(|_| "migration.serialize".to_string())
}

/// V4-02：只读生成迁移批次的新目标计划（逐行路径、文件名、跳过与阻断原因）。
#[tauri::command]
pub fn prod_bundle_migration_plan_target(
    state: State<'_, ProdState>,
    queue_kind: String,
    batch_id: String,
    target_dir: String,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let plan = state
        .service
        .bundle_migration_plan_target(&queue_kind, &batch_id, Path::new(&target_dir))
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(plan).map_err(|_| "migration.serialize".to_string())
}

/// V4-02：确认新目标计划：只接纳原计划摘要并同事务落盘授权与队列变更。
#[tauri::command]
pub fn prod_bundle_migration_confirm_target(
    state: State<'_, ProdState>,
    queue_kind: String,
    batch_id: String,
    target_dir: String,
    plan_digest: String,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let outcome = state
        .service
        .bundle_migration_confirm_target(
            &queue_kind,
            &batch_id,
            Path::new(&target_dir),
            &plan_digest,
        )
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(outcome).map_err(|_| "migration.serialize".to_string())
}

/// 确认迁移队列的新输出目标：补结算已核实发布的行，按新尝试身份续跑可续行。
#[tauri::command]
pub fn prod_bundle_migration_confirm(
    state: State<'_, ProdState>,
    queue_kind: String,
    batch_id: String,
    target_dir: String,
) -> Result<serde_json::Value, String> {
    // 迁移核对/续跑以恢复后的档库为准：先按统一门槛接库。
    state.ensure_archive();
    let outcome = state
        .service
        .bundle_migration_confirm(&queue_kind, &batch_id, Path::new(&target_dir))
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(outcome).map_err(|_| "migration.serialize".to_string())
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
