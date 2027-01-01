// V4-21/任务2 · 个人资源目录命令：投影、元数据操作与具名水印。
use super::*;

/// 目录投影请求。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceCatalogReq {
    #[serde(default)]
    pub query: String,
    /// true 时隐藏条目同时并入可见列表（「已隐藏」管理视图）。
    #[serde(default)]
    pub include_hidden: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceFavoriteReq {
    pub entry_id: String,
    pub favorite: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceHiddenReq {
    pub entry_id: String,
    pub hidden: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceRenameReq {
    pub entry_id: String,
    #[serde(default)]
    pub display_name: String,
    /// 模板条目必填（当前修订）；其余类别忽略。
    #[serde(default)]
    pub expected_revision: u64,
}

/// 个人资源目录：按搜索词投影全部类别；隐藏条目分列返回。
#[tauri::command]
pub fn prod_resource_catalog(
    state: State<'_, ProdState>,
    req: ResourceCatalogReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let page = state
        .service
        .resource_catalog(&req.query, req.include_hidden)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(page).map_err(|_| "resource.catalog_serialize".to_string())
}

/// 收藏 / 取消收藏一个目录条目（只改元数据）。
#[tauri::command]
pub fn prod_resource_set_favorite(
    state: State<'_, ProdState>,
    req: ResourceFavoriteReq,
) -> Result<(), String> {
    state.ensure_archive();
    state
        .service
        .resource_catalog_set_favorite(&req.entry_id, req.favorite)
        .map_err(|e| state.fail(e))
}

/// 隐藏 / 找回一个目录条目（只影响目录投影）。
#[tauri::command]
pub fn prod_resource_set_hidden(
    state: State<'_, ProdState>,
    req: ResourceHiddenReq,
) -> Result<(), String> {
    state.ensure_archive();
    state
        .service
        .resource_catalog_set_hidden(&req.entry_id, req.hidden)
        .map_err(|e| state.fail(e))
}

/// 改名一个目录条目（模板走模板元数据，其余写风格元数据显示名）。
#[tauri::command]
pub fn prod_resource_rename(
    state: State<'_, ProdState>,
    req: ResourceRenameReq,
) -> Result<(), String> {
    state.ensure_archive();
    state
        .service
        .resource_catalog_rename(&lumicraft_service::ResourceRenameRequest {
            entry_id: req.entry_id,
            display_name: req.display_name,
            expected_revision: req.expected_revision,
        })
        .map_err(|e| state.fail(e))
}

/// 全部具名水印（导出表单选用列表）。
#[tauri::command]
pub fn prod_resource_watermarks(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let list = state
        .service
        .resource_catalog_watermarks()
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(list).map_err(|_| "resource.watermarks_serialize".to_string())
}

/// 另存具名文字水印（导出表单显式另存）。
#[tauri::command]
pub fn prod_resource_save_watermark(
    state: State<'_, ProdState>,
    req: WatermarkSaveReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let record = state
        .service
        .resource_catalog_save_watermark(&lumicraft_service::WatermarkSaveRequest {
            name: req.name,
            watermark_text: req.watermark_text,
            corner: req.corner,
            relative_size_permille: req.relative_size_permille,
            opacity: req.opacity,
        })
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(record).map_err(|_| "resource.watermark_serialize".to_string())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WatermarkSaveReq {
    pub name: String,
    pub watermark_text: String,
    pub corner: String,
    pub relative_size_permille: i64,
    pub opacity: i64,
}

/// 删除一条具名水印；已填进表单的值不受影响。
#[tauri::command]
pub fn prod_resource_delete_watermark(
    state: State<'_, ProdState>,
    watermark_id: String,
) -> Result<bool, String> {
    state.ensure_archive();
    state
        .service
        .resource_catalog_delete_watermark(&watermark_id)
        .map_err(|e| state.fail(e))
}

/// V4-21/任务3 · 条目预览：预设/内置参考样例、模板清理后渲染、素材小图，
/// 其余给信息卡。
#[tauri::command]
pub fn prod_resource_preview(
    state: State<'_, ProdState>,
    entry_id: String,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let preview = state
        .service
        .resource_catalog_preview(&entry_id)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(preview).map_err(|_| "resource.preview_serialize".to_string())
}

/// V4-21/任务3 · 条目核验：按类别核对实际本机内容，不改任何内容。
#[tauri::command]
pub fn prod_resource_verify(
    state: State<'_, ProdState>,
    entry_id: String,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let verify = state
        .service
        .resource_catalog_verify(&entry_id)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(verify).map_err(|_| "resource.verify_serialize".to_string())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceReconnectReq {
    pub entry_id: String,
    pub path: String,
}

/// V4-21/任务3 · 条目重连：同身份补回、同名错件拒绝（保留原引用并提示显式替换）。
#[tauri::command]
pub fn prod_resource_reconnect(
    state: State<'_, ProdState>,
    req: ResourceReconnectReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let outcome = state
        .service
        .resource_catalog_reconnect(&req.entry_id, std::path::Path::new(&req.path))
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(outcome).map_err(|_| "resource.reconnect_serialize".to_string())
}

// ---- V4-21/任务4-5 · 服务端分享派生与正式发布 -------------------------------------

/// 派生请求（条目 + 逐资源授权 + 分享名）。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareDeriveReq {
    pub entries: Vec<String>,
    #[serde(default)]
    pub authorizations: Vec<lumicraft_service::share_derive::ShareAuthorization>,
    #[serde(default)]
    pub share_names: std::collections::BTreeMap<String, String>,
}

/// 模板可授权项清单（分享确认面板数据源）。
#[tauri::command]
pub fn prod_share_items(
    state: State<'_, ProdState>,
    entry_id: String,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let items = state
        .service
        .share_items(&entry_id)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(items).map_err(|_| "share.items_serialize".to_string())
}

/// 服务端派生：返回预检身份、逐行结论、清理摘要与派生小图（base64）。
#[tauri::command]
pub fn prod_share_derive_v2(
    state: State<'_, ProdState>,
    req: ShareDeriveReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let prepared = state
        .service
        .share_derive(&lumicraft_service::share_derive::ShareDeriveRequest {
            entries: req.entries,
            authorizations: req.authorizations,
            share_names: req.share_names,
        })
        .map_err(|e| state.fail(e))?;
    let thumbnails: std::collections::BTreeMap<String, String> = prepared
        .thumbnails
        .iter()
        .map(|(entry_id, png)| (entry_id.clone(), lumicraft_service::preset::base64(png)))
        .collect();
    Ok(json!({
        "previewKey": prepared.manifest.preview_key,
        "rows": prepared.manifest.rows,
        "templates": prepared.manifest.templates,
        "payloads": prepared.manifest.payloads,
        "dependencies": prepared.manifest.dependencies,
        "thumbnails": thumbnails,
    }))
}

/// 正式发布：只接收预检身份与目标位置。
#[tauri::command]
pub fn prod_share_publish_v2(
    state: State<'_, ProdState>,
    preview_key: String,
    path: String,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let outcome = state
        .service
        .share_publish(&preview_key, std::path::Path::new(&path))
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(outcome).map_err(|_| "share.publish_serialize".to_string())
}

/// 丢回执核对：按预检身份与目标位置核对实际包内容。
#[tauri::command]
pub fn prod_share_publish_result(
    state: State<'_, ProdState>,
    preview_key: String,
    path: String,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let outcome = state
        .service
        .share_publish_result(&preview_key, std::path::Path::new(&path))
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(outcome).map_err(|_| "share.result_serialize".to_string())
}

// ---- V4-21/任务6-7 · 目标档库真实索引的导入预检与确认导入 -------------------------

/// 导入预检（真实索引逐行决策 + 缺字体待补项）。
#[tauri::command]
pub fn prod_share_import_precheck(
    state: State<'_, ProdState>,
    path: String,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let precheck = state
        .service
        .share_import_precheck(std::path::Path::new(&path))
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(precheck).map_err(|_| "share.import_precheck_serialize".to_string())
}

/// 确认导入（选择逐行：导入（另名）/跳过；重复确认复用原结果）。
#[tauri::command]
pub fn prod_share_import_confirm(
    state: State<'_, ProdState>,
    req: ImportConfirmReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let outcome = state
        .service
        .share_import_confirm(&lumicraft_service::share_import_v2::ImportConfirmRequest {
            package_path: req.package_path,
            precheck_key: req.precheck_key,
            selections: req
                .selections
                .into_iter()
                .map(
                    |selection| lumicraft_service::share_import_v2::ImportSelection {
                        entry_id: selection.entry_id,
                        action: selection.action,
                        name: selection.name,
                    },
                )
                .collect(),
            op_id: req.op_id,
        })
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(outcome).map_err(|_| "share.import_confirm_serialize".to_string())
}

/// V4-21/任务10 · 引用核对：按类别扫描真实记录与备份位置（移除预检）。
#[tauri::command]
pub fn prod_resource_references(
    state: State<'_, ProdState>,
    entry_id: String,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let check = state
        .service
        .resource_references(&entry_id)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(check).map_err(|_| "resource.references_serialize".to_string())
}

// ---- V4-21/任务12 · 本机持久偏好快照与按组恢复默认值 ------------------------------

/// 偏好视图（白名单快照、小组、冲突说明与待应用候选）。
#[tauri::command]
pub fn prod_prefs_view(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    serde_json::to_value(state.service.user_prefs_view())
        .map_err(|_| "prefs.view_serialize".to_string())
}

/// 提交完整偏好快照（白名单之外拒绝；写成功才生效）。
#[tauri::command]
pub fn prod_prefs_commit(
    state: State<'_, ProdState>,
    values: std::collections::BTreeMap<String, String>,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let view = state
        .service
        .user_prefs_commit(&values)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(view).map_err(|_| "prefs.commit_serialize".to_string())
}

/// 按组恢复默认值（只移除选定组的白名单键）。
#[tauri::command]
pub fn prod_prefs_reset_groups(
    state: State<'_, ProdState>,
    groups: Vec<String>,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let view = state
        .service
        .user_prefs_reset_groups(&groups)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(view).map_err(|_| "prefs.reset_serialize".to_string())
}

/// 登记恢复候选（切库前复制到本机恢复操作目录）。
#[tauri::command]
pub fn prod_prefs_stage_candidate(
    state: State<'_, ProdState>,
    archive_id: String,
    prefs_digest: String,
    values: std::collections::BTreeMap<String, String>,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let view = state
        .service
        .user_prefs_stage_candidate(&archive_id, &prefs_digest, &values)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(view).map_err(|_| "prefs.stage_serialize".to_string())
}

/// 应用恢复候选的选定组。
#[tauri::command]
pub fn prod_prefs_apply_candidate(
    state: State<'_, ProdState>,
    archive_id: String,
    prefs_digest: String,
    groups: Vec<String>,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let view = state
        .service
        .user_prefs_apply_candidate(&archive_id, &prefs_digest, &groups)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(view).map_err(|_| "prefs.apply_serialize".to_string())
}

/// 取消或回退恢复候选。
#[tauri::command]
pub fn prod_prefs_cancel_candidate(
    state: State<'_, ProdState>,
    archive_id: String,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let view = state
        .service
        .user_prefs_cancel_candidate(&archive_id)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(view).map_err(|_| "prefs.cancel_serialize".to_string())
}

// ---- V4-21/任务11 · 永久回收与退休账本 ---------------------------------------------

/// 永久回收：逐条目核对引用与活动占用、先登记退休再清理归属对象。
#[tauri::command]
pub fn prod_resource_reclaim(
    state: State<'_, ProdState>,
    req: ReclaimReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let outcome = state
        .service
        .resource_reclaim(&lumicraft_service::resource_reclaim::ReclaimRequest {
            op_id: req.op_id,
            entry_ids: req.entry_ids,
        })
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(outcome).map_err(|_| "resource.reclaim_serialize".to_string())
}

/// 回收状态与退休账本（重开显示实际释放量与活动占用）。
#[tauri::command]
pub fn prod_resource_reclaim_history(
    state: State<'_, ProdState>,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    Ok(json!({
        "outcomes": state.service.resource_reclaim_history(),
        "retired": state.service.resource_retired_entries(),
        "protections": state.service.active_resource_protections(),
    }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReclaimReq {
    pub op_id: String,
    pub entry_ids: Vec<String>,
}

// ---- V4-21/任务9 · 存储清单与缓存管理 ---------------------------------------------

/// 存储清单：分类占用 + 缓存视图。
#[tauri::command]
pub fn prod_storage_inventory(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let inventory = state
        .service
        .storage_inventory()
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(inventory).map_err(|_| "storage.inventory_serialize".to_string())
}

/// 设置缓存软上限并立即回收（降低限额即释放）。
#[tauri::command]
pub fn prod_storage_cache_set_limit(
    state: State<'_, ProdState>,
    soft_limit_bytes: u64,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let view = state
        .service
        .storage_cache_set_limit(soft_limit_bytes)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(view).map_err(|_| "storage.limit_serialize".to_string())
}

/// 换缓存位置（校验可写 → 持久化 → 回收旧位置归属条目）。
#[tauri::command]
pub fn prod_storage_cache_switch_location(
    state: State<'_, ProdState>,
    path: String,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let view = state
        .service
        .storage_cache_switch_location(std::path::Path::new(&path))
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(view).map_err(|_| "storage.switch_serialize".to_string())
}

/// 清理缓存，返回实际释放字节与清理后视图。
#[tauri::command]
pub fn prod_storage_cache_clean(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let (freed, view) = state
        .service
        .storage_cache_clean()
        .map_err(|e| state.fail(e))?;
    Ok(json!({ "freedBytes": freed, "cache": view }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportSelectionReq {
    pub entry_id: String,
    pub action: String,
    pub name: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportConfirmReq {
    pub package_path: String,
    pub precheck_key: String,
    pub selections: Vec<ImportSelectionReq>,
    pub op_id: String,
}
