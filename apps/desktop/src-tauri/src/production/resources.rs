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
