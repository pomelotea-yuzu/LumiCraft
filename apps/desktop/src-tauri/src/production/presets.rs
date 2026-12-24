// FIX04 D3 · 预设、同步与试用命令：专属 wire 与回执组装随组。
use super::*;

/// C10：命名保存所选项的服务端快照请求。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PresetSaveReq {
    pub name: String,
    pub keys: Vec<String>,
    #[serde(default)]
    pub activation: Option<u64>,
    #[serde(default)]
    pub edit_context: Option<u64>,
    /// C13：显式 LUT 选择；缺省为未选，保持旧 C10 行为。
    #[serde(default)]
    pub lut: lumicraft_service::LutPatchSelection,
    /// C20：显式胶片选择；缺省为未选。
    #[serde(default)]
    pub film: lumicraft_service::patch::FilmPatchSelection,
}

/// C10：试用控制命令；`intent` 由前端在发请求前分配，服务按水位拒绝迟到请求。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PresetTrialReq {
    pub preset_id: String,
    pub intent: u64,
    #[serde(default)]
    pub keys: Vec<String>,
    /// V3-09：true=按预设全部项试套（旧约定）；false=仅勾选，空键即显式空集合。
    /// 缺省 true 保持旧调用方行为。
    #[serde(default = "default_all")]
    pub all: bool,
    #[serde(default)]
    pub activation: Option<u64>,
    #[serde(default)]
    pub edit_context: Option<u64>,
    #[serde(default)]
    pub base_revision: Option<u64>,
}

fn default_all() -> bool {
    true
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PresetTrialCancelReq {
    pub intent: u64,
    #[serde(default)]
    pub activation: Option<u64>,
    #[serde(default)]
    pub edit_context: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PresetApplyReq {
    pub intent: u64,
    pub token: u64,
    #[serde(default)]
    pub activation: Option<u64>,
    #[serde(default)]
    pub edit_context: Option<u64>,
    #[serde(default)]
    pub base_revision: Option<u64>,
}

/// UI02：参考小图请求；指纹不符的迟到回包在服务侧拒绝。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PresetThumbReq {
    pub preset_id: String,
    pub patch_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PresetThumbReleaseReq {
    pub token: u64,
}

/// C10：项选择器的稳定 key、标签与当前已确认值（不读草稿、不读圆盘位置）。
#[tauri::command]
pub fn prod_preset_candidates(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    let document = state
        .service
        .document()
        .ok_or_else(|| state.fail(ServiceError::NoSession))?;
    Ok(preset_candidates_for(&document))
}

fn preset_candidates_for(document: &lumicraft_core::EditDocument) -> serde_json::Value {
    let items: Vec<serde_json::Value> = lumicraft_core::C05_KEYS
        .iter()
        .map(|key| {
            let spec = lumicraft_core::spec_for_str(key).expect("C05 key 已注册");
            let value = document
                .global
                .get(&spec.key)
                .and_then(ParamValue::as_f32)
                .unwrap_or(spec.default);
            json!({
                "key": key,
                "label": label_of(key),
                "value": value,
                "default": spec.default,
            })
        })
        .collect();
    // C20-R11：胶片三项与基础项共用同一份选择表，默认／关闭也能明确勾选。
    let film_style = document
        .film_style
        .unwrap_or_else(lumicraft_core::FilmStyle::initial);
    let film_items = [
        lumicraft_core::FILM_TEXTURE_KEY,
        lumicraft_core::FILM_GRAIN_KEY,
        lumicraft_core::FILM_GLOW_KEY,
    ]
    .iter()
    .map(|key| {
        const OFF: lumicraft_core::FilmComponent = lumicraft_core::FilmComponent {
            enabled: false,
            strength_percent: 0,
        };
        let component = film_style.component(key).unwrap_or(OFF);
        json!({
            "key": key,
            "label": match *key {
                lumicraft_core::FILM_TEXTURE_KEY => "胶片质感",
                lumicraft_core::FILM_GRAIN_KEY => "颗粒",
                _ => "辉光",
            },
            "group": "胶片效果",
            "enabled": component.enabled,
            "value": component.strength_percent,
        })
    })
    .collect::<Vec<_>>();
    // V3-09：光色按项选择键，与标量／胶片共用同一份候选表。
    let light_items: Vec<serde_json::Value> = lumicraft_core::light_color_keys::ALL
        .iter()
        .map(|key| {
            json!({
                "key": key,
                "label": light_label(key),
                "group": lumicraft_core::light_color_keys::group_of(key),
            })
        })
        .collect();
    json!({
        "formatVersion": lumicraft_service::PATCH_FORMAT_VERSION_V4,
        "items": items,
        "filmItems": film_items,
        "lightItems": light_items,
    })
}

fn light_label(key: &str) -> &'static str {
    use lumicraft_core::light_color_keys as LCK;
    match key {
        LCK::LUMA_CURVE => "明度曲线",
        LCK::CURVE_RGB => "RGB 总曲线",
        LCK::CURVE_RED => "红通道曲线",
        LCK::CURVE_GREEN => "绿通道曲线",
        LCK::CURVE_BLUE => "蓝通道曲线",
        LCK::BAND_RED => "红色域",
        LCK::BAND_ORANGE => "橙色域",
        LCK::BAND_YELLOW => "黄色域",
        LCK::BAND_GREEN => "绿色域",
        LCK::BAND_CYAN => "青色域",
        LCK::BAND_BLUE => "蓝色域",
        LCK::BAND_PURPLE => "紫色域",
        LCK::BAND_MAGENTA => "洋红色域",
        LCK::SPLIT => "自定义分色",
        LCK::GRADING => "四区分级",
        LCK::MONOCHROME => "黑白混色",
        LCK::GROUP_BASE_TONE => "基础明暗开关",
        LCK::GROUP_VIBRANCE => "浓淡开关",
        LCK::GROUP_CURVES => "曲线开关",
        LCK::GROUP_SPLIT => "分色开关",
        LCK::GROUP_GRADING => "分级开关",
        LCK::GROUP_TEXTURE => "质感开关",
        _ => "光色",
    }
}

/// C10：把当前确认编辑的所选参数命名保存为本机预设。
#[tauri::command]
pub fn prod_preset_save(
    state: State<'_, ProdState>,
    req: PresetSaveReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let record = state
        .service
        .save_preset_typed(
            &req.name,
            &req.keys,
            req.lut,
            &req.film,
            req.activation,
            req.edit_context,
        )
        .map_err(|e| state.fail(e))?;
    Ok(json!({
        "id": record.id,
        "name": record.name,
        "formatVersion": record.patch.format_version,
    }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StyleImportReq {
    pub path: String,
}

/// V3-09：导入一份显影预设文件（`.lrtemplate` / `.xmp`）。
#[tauri::command]
pub fn prod_style_import_preset(
    state: State<'_, ProdState>,
    req: StyleImportReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let outcome = state
        .service
        .import_develop_preset(std::path::Path::new(&req.path))
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(&outcome).map_err(|_| state.fail(ServiceError::Fault("style.import.wire")))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StyleMetaReq {
    pub kind: String,
    pub resource_id: String,
    #[serde(default)]
    pub favorite: bool,
    #[serde(default)]
    pub display_name: String,
}

fn style_kind(kind: &str) -> Result<lumicraft_service::StyleKind, String> {
    match kind {
        "preset" => Ok(lumicraft_service::StyleKind::Preset),
        "lut" => Ok(lumicraft_service::StyleKind::Lut),
        other => Err(format!("未知风格类别: {other}")),
    }
}

/// V3-09：收藏预设或 LUT；只改目录元数据，不改成像身份。
#[tauri::command]
pub fn prod_style_favorite(
    state: State<'_, ProdState>,
    req: StyleMetaReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    state
        .service
        .set_style_favorite(style_kind(&req.kind)?, &req.resource_id, req.favorite)
        .map_err(|e| state.fail(e))?;
    Ok(json!({ "ok": true }))
}

/// V3-09：改显示名；空名恢复资源原名。
#[tauri::command]
pub fn prod_style_rename(
    state: State<'_, ProdState>,
    req: StyleMetaReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    state
        .service
        .rename_style(style_kind(&req.kind)?, &req.resource_id, &req.display_name)
        .map_err(|e| state.fail(e))?;
    Ok(json!({ "ok": true }))
}

/// V3-09：预设短列表。坏项按条给出原因，不能试用或应用。
#[tauri::command]
pub fn prod_preset_list(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let entries = state.service.list_presets().map_err(|e| state.fail(e))?;
    Ok(json!({
        "items": entries.iter().map(|entry| json!({
            "id": entry.id,
            "name": entry.name,
            "usable": entry.usable,
            "reason": entry.reason,
            "patchId": entry.patch_id,
            "keys": entry.keys,
            "categories": entry.categories,
        })).collect::<Vec<_>>(),
    }))
}

/// UI02：按预设补丁生成参考小图，载荷租约保留到前端明确归还。
#[tauri::command]
pub fn prod_preset_thumbnail(
    state: State<'_, ProdState>,
    req: PresetThumbReq,
) -> Result<serde_json::Value, String> {
    let thumb = state
        .service
        .preset_thumbnail(&req.preset_id, &req.patch_id)
        .map_err(|e| state.fail(e))?;
    Ok(json!({
        "token": thumb.token,
        "patchId": thumb.patch_id,
        "pngBase64": thumb.png_base64,
        "bytes": thumb.bytes,
    }))
}

/// UI02：前端已收取或丢弃载荷时归还实际的 IPC 租约。
#[tauri::command]
pub fn prod_preset_thumb_release(
    state: State<'_, ProdState>,
    req: PresetThumbReleaseReq,
) -> serde_json::Value {
    json!({ "released": state.service.release_preset_thumbnail(req.token) })
}

fn trial_ack_json(ack: &lumicraft_service::TrialAck) -> serde_json::Value {
    json!({
        "token": ack.token,
        "intent": ack.intent,
        "activationId": ack.activation_id,
        "editContext": ack.edit_context,
        "baseRevision": ack.base_revision,
        "renderGeneration": ack.render_generation,
        "keys": ack.keys,
        "effects": ack.effects,
    })
}

/// C10：开始／换项试用。候选只供预览，不确认、不保存、不影响导出。
#[tauri::command]
pub fn prod_preset_trial(
    state: State<'_, ProdState>,
    req: PresetTrialReq,
) -> Result<serde_json::Value, String> {
    let ack = state
        .service
        .trial_begin_selected(
            req.intent,
            &req.preset_id,
            &req.keys,
            req.all,
            req.activation,
            req.edit_context,
            req.base_revision,
        )
        .map_err(|e| state.fail(e))?;
    Ok(trial_ack_json(&ack))
}

/// C10：取消试用，回到确认态；先到的取消会挡住迟到的旧开始。
#[tauri::command]
pub fn prod_preset_trial_cancel(
    state: State<'_, ProdState>,
    req: PresetTrialCancelReq,
) -> Result<serde_json::Value, String> {
    let ack = state
        .service
        .trial_cancel(req.intent, req.activation, req.edit_context)
        .map_err(|e| state.fail(e))?;
    Ok(trial_ack_json(&ack))
}

/// C10：切工具、离页或离开面板时作废试用，回到确认态。
#[tauri::command]
pub fn prod_preset_trial_invalidate(state: State<'_, ProdState>) -> serde_json::Value {
    state.service.invalidate_trial();
    json!({ "invalidated": true })
}

/// C10：明确应用有效试用，走单图确认与自动保存。
#[tauri::command]
pub fn prod_preset_apply(
    state: State<'_, ProdState>,
    req: PresetApplyReq,
) -> Result<serde_json::Value, String> {
    let outcome = state
        .service
        .trial_apply(
            req.intent,
            req.token,
            req.activation,
            req.edit_context,
            req.base_revision,
        )
        .map_err(|e| state.fail(e))?;
    let (revision, changed) = match outcome {
        CommitOutcome::Committed {
            revision, changed, ..
        } => (revision, changed),
        CommitOutcome::Unchanged { revision, .. } => (revision, false),
    };
    Ok(json!({
        "revision": revision,
        "changed": changed,
        "renderGeneration": state.service.render_generation(),
        "saveState": save_state_json(&state.service.save_state()),
    }))
}

/// C10：同步批次结果的可读回执。
fn sync_batch_json(batch: &lumicraft_service::SyncBatch) -> serde_json::Value {
    let outcome = |item: &lumicraft_service::SyncItem| match &item.outcome {
        SyncOutcome::Saved { revision } => json!({ "kind": "saved", "revision": revision }),
        SyncOutcome::Unchanged => json!({ "kind": "unchanged" }),
        SyncOutcome::Skipped { reason } => json!({ "kind": "skipped", "reason": reason }),
        SyncOutcome::Failed { reason } => json!({ "kind": "failed", "reason": reason }),
        SyncOutcome::NotRun => json!({ "kind": "notRun" }),
    };
    json!({
        "id": batch.id,
        "undoBatchId": batch.batch_id,
        "done": batch.done,
        "stopped": batch.stopped,
        "items": batch.items.iter().map(|item| json!({
            "photoId": item.photo_id,
            "rowId": item.row_id,
            "variantId": item.variant_id,
            "outcome": outcome(item),
        })).collect::<Vec<_>>(),
    })
}

/// UI03 T04：同步确认窗的只读预查；只列方案头与指针，不改变任何状态。
#[tauri::command]
pub fn prod_sync_precheck(
    state: State<'_, ProdState>,
    req: SyncPrecheckRequest,
) -> Result<serde_json::Value, String> {
    let precheck = state
        .service
        .sync_precheck(&req)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(precheck)
        .map_err(|_| state.fail(ServiceError::Fault("sync.precheck.wire")))
}

/// V4-10/2：同步确认窗的文件小图；工作区与保存组图范围共用同一解析。
#[tauri::command]
pub async fn prod_sync_thumbnail(
    state: State<'_, ProdState>,
    workspace_id: String,
    photo_id: String,
) -> Result<tauri::ipc::Response, String> {
    let service = Arc::clone(&state.service);
    let (bytes, _lease) = tauri::async_runtime::spawn_blocking(move || {
        service.sync_thumbnail(&workspace_id, &photo_id)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| state.fail(e))?;
    Ok(tauri::ipc::Response::new(bytes))
}

/// 先按目标准备只读效果预览，确认时只消费用户已看的结果。
#[tauri::command]
pub async fn prod_sync_preview(
    state: State<'_, ProdState>,
    req: SyncRequest,
    choices: Vec<lumicraft_service::sync::SyncMaskChoice>,
) -> Result<lumicraft_service::sync::SyncPreview, String> {
    if req.source_confirmation.is_none()
        || req.target_variants.iter().any(|row| {
            row.expectation.is_none() || row.binding_sha256.as_deref().is_none_or(str::is_empty)
        })
    {
        return Err(state.fail(ServiceError::Fault("sync.target_shape")));
    }
    let service = state.service.clone();
    tauri::async_runtime::spawn_blocking(move || service.sync_preview(&req, &choices))
        .await
        .map_err(|_| state.fail(ServiceError::Fault("sync.preview_worker")))?
        .map_err(|error| state.fail(error))
}

#[tauri::command]
pub async fn prod_sync_saved_source(
    state: State<'_, ProdState>,
    workspace_id: String,
    reference: lumicraft_service::sync::SyncSourceConfirmation,
) -> Result<serde_json::Value, String> {
    let service = state.service.clone();
    let (activation, document) = tauri::async_runtime::spawn_blocking(move || {
        service.sync_saved_source(&workspace_id, &reference)
    })
    .await
    .map_err(|_| state.fail(ServiceError::Fault("sync.source_worker")))?
    .map_err(|error| state.fail(error))?;
    Ok(json!({
        "activationId": activation,
        "document": document_json(&document),
        "candidates": preset_candidates_for(&document),
    }))
}

#[tauri::command]
pub fn prod_sync_photo_set(
    state: State<'_, ProdState>,
    set_id: String,
    revision: u64,
) -> Result<serde_json::Value, String> {
    state
        .service
        .sync_photo_set_workspace(&set_id, revision)
        .map_err(|error| state.fail(error))
}

#[tauri::command]
pub fn prod_sync_discard_preview(state: State<'_, ProdState>, token: u64) {
    state.service.sync_discard_preview(token);
}

#[tauri::command]
pub fn prod_sync_begin(
    state: State<'_, ProdState>,
    token: u64,
) -> Result<serde_json::Value, String> {
    let job = state
        .service
        .sync_begin_preview(token)
        .map_err(|e| state.fail(e))?;
    state
        .service
        .sync_start(job.id)
        .map_err(|e| state.fail(e))?;
    Ok(json!({ "id": job.id }))
}

/// C10：读批次回执；已结算或编号不符返回 `null`。
#[tauri::command]
pub fn prod_sync_status(state: State<'_, ProdState>, id: u64) -> Result<serde_json::Value, String> {
    Ok(state
        .service
        .sync_status(id)
        .as_ref()
        .map(sync_batch_json)
        .unwrap_or_default())
}

/// C10：停止剩余目标；已提交项保留。
#[tauri::command]
pub fn prod_sync_stop(state: State<'_, ProdState>, id: u64) -> Result<serde_json::Value, String> {
    state.service.sync_stop(id).map_err(|e| state.fail(e))?;
    Ok(json!({ "stopped": true }))
}

#[tauri::command]
pub fn prod_sync_pending_undo(state: State<'_, ProdState>) -> Result<Option<String>, String> {
    state.service.sync_pending_undo().map_err(|e| state.fail(e))
}

#[tauri::command]
pub async fn prod_sync_undo(
    state: State<'_, ProdState>,
    batch_id: String,
) -> Result<serde_json::Value, String> {
    let service = state.service.clone();
    let activation = service.activation_id();
    let (record, blocked) =
        tauri::async_runtime::spawn_blocking(move || service.sync_undo_checked(Some(&batch_id)))
            .await
            .map_err(|_| state.fail(ServiceError::Fault("sync.undo_worker")))?
            .map_err(|e| state.fail(e))?;
    Ok(
        json!({ "batchId": record.batch_id, "undone": record.entries.len(), "blocked": blocked,
            "reloadedActive": state.service.activation_id() != activation }),
    )
}

#[tauri::command]
pub async fn prod_sync_retry_preview(
    state: State<'_, ProdState>,
    id: u64,
    choices: Vec<lumicraft_service::sync::SyncMaskChoice>,
) -> Result<lumicraft_service::sync::SyncPreview, String> {
    let service = state.service.clone();
    tauri::async_runtime::spawn_blocking(move || service.sync_retry_preview(id, &choices))
        .await
        .map_err(|_| state.fail(ServiceError::Fault("sync.retry_worker")))?
        .map_err(|error| state.fail(error))
}
