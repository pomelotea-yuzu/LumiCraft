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

fn save_scalar_items(document: &lumicraft_core::EditDocument) -> Vec<serde_json::Value> {
    use lumicraft_core::{C05_KEYS, ParamValue, spec_for_str};
    let mut out = Vec::new();
    for key in C05_KEYS {
        let Some(spec) = spec_for_str(key) else {
            continue;
        };
        let value = document
            .global
            .get(&spec.key)
            .and_then(ParamValue::as_f32)
            .unwrap_or(spec.default);
        let modified = (value - spec.default).abs() > 1e-6;
        let group = match key {
            "exposure.ev" | "tone.brightness" | "tone.highlights" | "tone.shadows"
            | "tone.whites" | "tone.blacks" | "tone.contrast" => "明暗",
            "color.temperature" | "color.tint" | "color.vibrance" | "color.saturation" => "色彩",
            _ => "质感与锐化",
        };
        out.push(json!({
            "key": key, "label": label_of(key), "group": group, "kind": "scalar",
            "value": value, "default": spec.default, "modified": modified,
            "available": true, "reason": null, "enabled": null,
            "defaultSelected": modified, "photoScoped": false, "combo": true,
        }));
    }
    for (key, label) in [("detail.sharpen", "锐化"), ("detail.denoise", "降噪")] {
        let Some(spec) = spec_for_str(key) else {
            continue;
        };
        let value = document
            .global
            .get(&spec.key)
            .and_then(ParamValue::as_f32)
            .unwrap_or(spec.default);
        let modified = (value - spec.default).abs() > 1e-6;
        out.push(json!({
            "key": key, "label": label, "group": "质感与锐化", "kind": "scalar",
            "value": value, "default": spec.default, "modified": modified,
            "available": true, "reason": null, "enabled": null,
            "defaultSelected": modified, "photoScoped": false, "combo": true,
        }));
    }
    out
}

/// V4-13：保存预设的候选项目（可复用项、已调整/默认区分与照片专属说明）。
fn style_save_candidates_for(document: &lumicraft_core::EditDocument) -> serde_json::Value {
    let mut items = save_scalar_items(document);
    for (group, mut item) in light_sync_items(document) {
        item["group"] = json!(match group {
            "curves" => "曲线",
            "tone" => "明暗",
            "detail" => "质感与锐化",
            _ => "色彩",
        });
        item["kind"] = json!("light");
        item["defaultSelected"] =
            json!(item["modified"] == json!(true) && item["available"] == json!(true));
        items.push(item);
    }
    for mut item in style_sync_items(document, true) {
        let key = item["key"].as_str().unwrap_or_default().to_string();
        if key == lumicraft_service::patch::LUT_PATCH_KEY {
            continue;
        }
        let kind = item["kind"].as_str().unwrap_or("").to_string();
        item["group"] = json!(if kind == "film" {
            "胶片效果"
        } else {
            "创意风格"
        });
        items.push(item);
    }
    // V4-13：全图 LUT 序列（含启停与次序）可作为预设保存；只有蒙版条目时说明跳过原因。
    let (stack, _) = lumicraft_service::lut_stack::working_stack(document);
    if !stack.entries.is_empty() {
        let full: Vec<&lumicraft_core::LutStackEntry> = stack
            .entries
            .iter()
            .filter(|entry| entry.mask_id.is_none())
            .collect();
        let masked_only = full.is_empty();
        let label = if full.len() > 1 {
            format!("全图 LUT 序列（{} 条）", full.len())
        } else {
            "全图 LUT".to_string()
        };
        items.push(json!({
            "key": lumicraft_service::patch::LUT_PATCH_KEY,
            "label": label,
            "group": "风格",
            "kind": "lut",
            "value": full.first().map(|entry| entry.strength_percent),
            "default": null,
            "modified": !masked_only,
            "available": !masked_only,
            "reason": if masked_only { Some("style.lut_masked") } else { None },
            "enabled": Some(full.iter().any(|entry| entry.enabled)),
            "defaultSelected": !masked_only,
            "photoScoped": false,
            "combo": true,
        }));
    }
    // 照片专属段单独说明不可复用，不静默丢弃。
    let scoped: [(&str, &str, bool); 6] = [
        (
            "scope.manual_masks",
            "局部蒙版与局部调整",
            document.manual_masks.is_some(),
        ),
        ("scope.portrait", "人像精修", document.portrait.is_some()),
        (
            "scope.depth",
            "虚化、景深与动态模糊",
            document.photo_blur.is_some() || document.lens_blur.is_some(),
        ),
        (
            "scope.layers",
            "图层合成",
            document.layer_composition.is_some() || document.composition.is_some(),
        ),
        (
            "scope.generative",
            "生成式处理",
            document.generative.is_some(),
        ),
        (
            "scope.geometry",
            "构图与裁切",
            !document.framing.is_neutral() || document.crop.is_some(),
        ),
    ];
    for (key, label, present) in scoped {
        if present {
            items.push(json!({
                "key": key, "label": label, "group": "本片专属（不可保存）", "kind": "photo",
                "value": null, "default": null, "modified": true,
                "available": false, "reason": "style.photo_scoped", "enabled": null,
                "defaultSelected": false, "photoScoped": true, "combo": false,
            }));
        }
    }
    json!({ "formatVersion": 1, "items": items })
}

/// V4-13：读取当前确认版本的保存预设候选（标量/光色/胶片/创意与照片专属说明）。
#[tauri::command]
pub fn prod_style_save_candidates(
    state: State<'_, ProdState>,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let document = state
        .service
        .document()
        .ok_or_else(|| state.fail(ServiceError::NoSession))?;
    Ok(style_save_candidates_for(&document))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StyleSettleReq {
    pub activation: Option<u64>,
    pub token: u64,
    pub intent: u64,
    #[serde(default)]
    pub candidate: u64,
}

/// V4-13：按原身份核对风格候选确认是否接纳、实际修订与保存状态（回执丢失时用）。
#[tauri::command]
pub fn prod_style_candidate_settle(
    state: State<'_, ProdState>,
    req: StyleSettleReq,
) -> serde_json::Value {
    let activation_id = req
        .activation
        .unwrap_or_else(|| state.service.activation_id());
    match state.service.style_candidate_settlement(
        activation_id,
        req.token,
        req.intent,
        req.candidate,
    ) {
        Some(settlement) => match settlement.outcome {
            lumicraft_service::StyleCandidateOutcome::Applied { revision } => json!({
                "state": "applied",
                "revision": revision,
                "renderGeneration": state.service.render_generation(),
                "saveState": save_state_json(&state.service.save_state()),
            }),
            lumicraft_service::StyleCandidateOutcome::Rejected { reason } => json!({
                "state": "rejected",
                "reason": reason,
                "saveState": save_state_json(&state.service.save_state()),
            }),
        },
        None => json!({
            "state": "unknown",
            "saveState": save_state_json(&state.service.save_state()),
        }),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StyleImportBatchReq {
    pub paths: Vec<String>,
}

/// V4-13：风格批量导入（拖入或选择器）；目录递归枚举 `.cube`，进度由状态命令轮询。
#[tauri::command]
pub fn prod_style_import_batch(
    state: State<'_, ProdState>,
    req: StyleImportBatchReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let paths: Vec<std::path::PathBuf> = req
        .paths
        .into_iter()
        .map(std::path::PathBuf::from)
        .collect();
    let status = state
        .service
        .start_style_import(&paths)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(&status).map_err(|_| state.fail(ServiceError::Fault("style.import.wire")))
}

/// V4-13：查询当前或指定导入作业的进度与逐文件报告。
#[tauri::command]
pub fn prod_style_import_status(
    state: State<'_, ProdState>,
    job_id: Option<u64>,
) -> Option<serde_json::Value> {
    let status = state.service.style_import_status(job_id)?;
    serde_json::to_value(status).ok()
}

/// V4-13：停止导入；当前单文件完成后收尾。
#[tauri::command]
pub fn prod_style_import_stop(state: State<'_, ProdState>, job_id: u64) -> serde_json::Value {
    json!({ "stopped": state.service.stop_style_import(job_id) })
}

/// V4-13：继续导入（重试失败／不可读目录／原选择）。
#[tauri::command]
pub fn prod_style_import_retry(
    state: State<'_, ProdState>,
    job_id: u64,
    scope: String,
) -> Result<serde_json::Value, String> {
    let status = state
        .service
        .retry_style_import(job_id, &scope)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(status).map_err(|_| state.fail(ServiceError::Fault("style.import.wire")))
}

/// V4-13：统一风格目录分页（个人预设、LUT、自研内置风格共用）。
#[tauri::command]
pub fn prod_style_catalog(
    state: State<'_, ProdState>,
    req: lumicraft_service::StyleCatalogRequest,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let page = state
        .service
        .style_catalog_list(&req)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(&page).map_err(|_| state.fail(ServiceError::Fault("style.catalog.wire")))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StyleItemReq {
    pub item_id: String,
}

/// V4-13：目录条目详情（预设含逐项兼容报告与转换值）。
#[tauri::command]
pub fn prod_style_catalog_detail(
    state: State<'_, ProdState>,
    req: StyleItemReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let detail = state
        .service
        .style_catalog_detail(&req.item_id)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(&detail).map_err(|_| state.fail(ServiceError::Fault("style.catalog.wire")))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StyleFavoriteReq {
    pub item_id: String,
    pub favorite: bool,
}

/// V4-13：收藏/取消收藏目录条目。
#[tauri::command]
pub fn prod_style_item_favorite(
    state: State<'_, ProdState>,
    req: StyleFavoriteReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    state
        .service
        .set_catalog_favorite(&req.item_id, req.favorite)
        .map_err(|e| state.fail(e))?;
    Ok(json!({ "ok": true }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StyleRenameReq {
    pub item_id: String,
    pub display_name: String,
}

/// V4-13：改名目录条目；空名恢复资源原名。
#[tauri::command]
pub fn prod_style_item_rename(
    state: State<'_, ProdState>,
    req: StyleRenameReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    state
        .service
        .rename_catalog_item(&req.item_id, &req.display_name)
        .map_err(|e| state.fail(e))?;
    Ok(json!({ "ok": true }))
}

/// V4-13：当前照片风格小图（有界适窗候选渲染 + 缓存 + IPC 租约）。
#[tauri::command]
pub async fn prod_style_thumbnail(
    state: State<'_, ProdState>,
    req: lumicraft_service::StyleThumbRequest,
) -> Result<serde_json::Value, String> {
    let service = state.service.clone();
    let thumb = tauri::async_runtime::spawn_blocking(move || service.style_thumbnail(&req))
        .await
        .map_err(|_| state.fail(ServiceError::Fault("style.thumb.worker")))?
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(&thumb).map_err(|_| state.fail(ServiceError::Fault("style.thumb.wire")))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StyleThumbReleaseReq {
    pub token: u64,
}

/// V4-13：前端收取或丢弃小图载荷后归还租约。
#[tauri::command]
pub fn prod_style_thumb_release(
    state: State<'_, ProdState>,
    req: StyleThumbReleaseReq,
) -> serde_json::Value {
    json!({ "released": state.service.release_style_thumbnail(req.token) })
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
    let (revision, changed) = match &outcome {
        CommitOutcome::Committed {
            revision, changed, ..
        } => (*revision, *changed),
        CommitOutcome::Unchanged { revision, .. } => (*revision, false),
    };
    let document = match &outcome {
        CommitOutcome::Committed { document, .. } | CommitOutcome::Unchanged { document, .. } => {
            document
        }
    };
    Ok(json!({
        "revision": revision,
        "changed": changed,
        "document": document_json(document),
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
            "saved": item.saved.as_ref().map(|saved| json!({
                "variantId": saved.variant_id,
                "variantName": saved.variant_name,
                "revision": saved.revision,
                "revisionToken": saved.revision_token,
                "action": saved.action,
            })),
            "applied": item.applied.iter().map(|entry| json!({
                "key": entry.key,
                "status": entry.status,
                "reason": entry.reason,
            })).collect::<Vec<_>>(),
            "nextStep": item.next_step,
        })).collect::<Vec<_>>(),
    })
}

/// V4-10/10：按确认前已知标识返回的接纳回执（状态、批次与启动标记）。
fn sync_confirm_json(receipt: &lumicraft_service::SyncConfirmReceipt) -> serde_json::Value {
    json!({
        "token": receipt.token,
        "state": receipt.state,
        "jobId": receipt.job_id,
        "started": receipt.started,
        "reason": receipt.reason,
        "rows": receipt.rows,
        "cancelRequested": receipt.cancel_requested,
        "batch": receipt.batch.as_ref().map(sync_batch_json),
    })
}

async fn confirm_sync(
    service: Arc<lumicraft_service::EditorService>,
    token: u64,
    rows: Option<Vec<usize>>,
) -> Result<lumicraft_service::SyncConfirmReceipt, ServiceError> {
    tauri::async_runtime::spawn_blocking(move || {
        let receipt = service.sync_confirm(token, rows)?;
        if receipt.started
            && let Some(job_id) = receipt.job_id
            && service.sync_start(job_id).is_err()
        {
            let _ = service.sync_start_failed(job_id);
            if let Some(settled) = service.sync_confirm_state(token) {
                return Ok(settled);
            }
        }
        Ok(receipt)
    })
    .await
    .map_err(|_| ServiceError::Fault("sync.begin_worker"))?
}

/// V4-10/10：按确认前已知标识接纳预览计划；重复确认返回原状态，启动失败结算为未执行。
#[tauri::command]
pub async fn prod_sync_confirm(
    state: State<'_, ProdState>,
    token: u64,
    rows: Option<Vec<usize>>,
) -> Result<serde_json::Value, String> {
    let service = state.service.clone();
    let receipt = confirm_sync(service, token, rows)
        .await
        .map_err(|error| state.fail(error))?;
    Ok(sync_confirm_json(&receipt))
}

/// V4-10/10：按确认前已知标识查询接纳状态。
#[tauri::command]
pub fn prod_sync_confirm_state(
    state: State<'_, ProdState>,
    token: u64,
) -> Option<serde_json::Value> {
    state
        .service
        .sync_confirm_state(token)
        .map(|receipt| sync_confirm_json(&receipt))
}

/// V4-10/10：取消确认前计划，或接纳后请求停止尚未执行的行。
#[tauri::command]
pub fn prod_sync_cancel_confirmation(
    state: State<'_, ProdState>,
    token: u64,
) -> Option<serde_json::Value> {
    state
        .service
        .sync_cancel_confirmation(token)
        .map(|receipt| sync_confirm_json(&receipt))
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

/// V4-10/8：打开增量预览会话，只列出目标元数据行，候选与前后帧按需请求。
#[tauri::command]
pub async fn prod_sync_preview_open(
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
    tauri::async_runtime::spawn_blocking(move || service.sync_preview_open(&req, &choices))
        .await
        .map_err(|_| state.fail(ServiceError::Fault("sync.preview_worker")))?
        .map_err(|error| state.fail(error))
}

/// V4-10/8：准备单行候选，不生成前后帧；失败后可再次调用重试。
#[tauri::command]
pub async fn prod_sync_preview_row(
    state: State<'_, ProdState>,
    token: u64,
    row_id: usize,
) -> Result<lumicraft_service::sync::PreviewRow, String> {
    let service = state.service.clone();
    tauri::async_runtime::spawn_blocking(move || service.sync_preview_row(token, row_id))
        .await
        .map_err(|_| state.fail(ServiceError::Fault("sync.preview_worker")))?
        .map_err(|error| state.fail(error))
}

/// V4-10/8：为当前及邻近行按需生成前后帧；旧帧由服务按窗口回收。
#[tauri::command]
pub async fn prod_sync_preview_frames(
    state: State<'_, ProdState>,
    token: u64,
    row_ids: Vec<usize>,
) -> Result<lumicraft_service::sync::SyncFrames, String> {
    let service = state.service.clone();
    tauri::async_runtime::spawn_blocking(move || service.sync_preview_frames(token, &row_ids))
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
    let lut_ok = source_lut_available(&state.service, &document);
    Ok(json!({
        "activationId": activation,
        "syncCandidates": sync_candidates_for(&document, lut_ok),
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
pub async fn prod_sync_begin(
    state: State<'_, ProdState>,
    token: u64,
    rows: Option<Vec<usize>>,
) -> Result<serde_json::Value, String> {
    let service = state.service.clone();
    let receipt = confirm_sync(service, token, rows)
        .await
        .map_err(|e| state.fail(e))?;
    Ok(json!({
        "id": receipt.job_id,
        "state": receipt.state,
        "jobId": receipt.job_id,
        "batch": receipt.batch.as_ref().map(sync_batch_json),
    }))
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

/// V4-10/13：撤回前只读预查：逐行动作、实际落盘版本、可恢复状态与受阻原因。
#[tauri::command]
pub async fn prod_sync_undo_preview(
    state: State<'_, ProdState>,
    batch_id: Option<String>,
) -> Result<serde_json::Value, String> {
    let service = state.service.clone();
    let preview = tauri::async_runtime::spawn_blocking(move || {
        service.sync_undo_preview_checked(batch_id.as_deref())
    })
    .await
    .map_err(|_| state.fail(ServiceError::Fault("sync.undo_worker")))?
    .map_err(|e| state.fail(e))?;
    serde_json::to_value(preview).map_err(|_| state.fail(ServiceError::Fault("sync.undo_wire")))
}

/// V4-10/13：执行已展示可恢复且明确选中的行凭据；窗口刷新与写入结果分开回传。
#[tauri::command]
pub async fn prod_sync_undo_execute(
    state: State<'_, ProdState>,
    batch_id: Option<String>,
    token: u64,
    credentials: Vec<lumicraft_service::SyncUndoCredential>,
) -> Result<serde_json::Value, String> {
    let service = state.service.clone();
    let activation = service.activation_id();
    let result = tauri::async_runtime::spawn_blocking(move || {
        service.sync_undo_execute_checked(batch_id.as_deref(), token, &credentials)
    })
    .await
    .map_err(|_| state.fail(ServiceError::Fault("sync.undo_worker")))?
    .map_err(|e| state.fail(e))?;
    let mut value = serde_json::to_value(&result)
        .map_err(|_| state.fail(ServiceError::Fault("sync.undo_wire")))?;
    let reloaded = state.service.activation_id() != activation;
    if let Some(obj) = value.as_object_mut() {
        obj.insert("reloadedActive".into(), json!(reloaded));
        if reloaded
            && let Some(group) = state.service.workspace_snapshot()
            && let Some(photo_id) = group.current.clone()
            && let Ok(path) = state.service.workspace_path(&group.id, &photo_id)
        {
            let mut open = super::workspace::open_json(&state, &path);
            if let Some(open_obj) = open.as_object_mut() {
                open_obj.insert("workspace".into(), group.wire());
            }
            obj.insert("open".into(), open);
        }
    }
    Ok(value)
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

/// V4-10/3：同步确认窗的分组候选；从已确认来源取稳定键、分组、基线改动与可用状态。
#[tauri::command]
pub fn prod_sync_candidates(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    let document = state
        .service
        .document()
        .ok_or_else(|| state.fail(ServiceError::NoSession))?;
    let lut_ok = source_lut_available(&state.service, &document);
    Ok(sync_candidates_for(&document, lut_ok))
}

fn source_lut_available(service: &EditorService, document: &lumicraft_core::EditDocument) -> bool {
    !service.document_has_missing_lut(document)
}

fn raw_sync_item(key: &str, label: &str, group: &str, kind: &str) -> serde_json::Value {
    json!({
        "key": key,
        "label": label,
        "group": group,
        "kind": kind,
        "value": null,
        "default": null,
        "enabled": null,
        "sourceId": null,
        "strength": null,
        "modified": false,
        "available": true,
        "reason": null,
        "defaultSelected": false,
        "combo": true,
        "photoScoped": false,
    })
}

fn scalar_sync_items(
    document: &lumicraft_core::EditDocument,
) -> Vec<(&'static str, serde_json::Value)> {
    use lumicraft_core::{C05_KEYS, ParamValue, spec_for_str};
    let mut out = Vec::new();
    for key in C05_KEYS {
        let Some(spec) = spec_for_str(key) else {
            continue;
        };
        let group = match key {
            "exposure.ev" | "tone.brightness" | "tone.highlights" | "tone.shadows"
            | "tone.whites" | "tone.blacks" | "tone.contrast" => "tone",
            "color.temperature" | "color.tint" | "color.vibrance" | "color.saturation" => "color",
            _ => "detail",
        };
        let value = document
            .global
            .get(&spec.key)
            .and_then(ParamValue::as_f32)
            .unwrap_or(spec.default);
        let modified = (value - spec.default).abs() > 1e-6;
        let mut item = raw_sync_item(key, label_of(key), group, "scalar");
        item["value"] = json!(value);
        item["default"] = json!(spec.default);
        item["modified"] = json!(modified);
        item["defaultSelected"] = json!(modified);
        out.push((group, item));
    }
    out
}

fn light_sync_group(key: &str) -> &'static str {
    use lumicraft_core::light_color_keys as LCK;
    match key {
        LCK::LUMA_CURVE
        | LCK::CURVE_RGB
        | LCK::CURVE_RED
        | LCK::CURVE_GREEN
        | LCK::CURVE_BLUE
        | LCK::GROUP_CURVES => "curves",
        LCK::GROUP_BASE_TONE => "tone",
        LCK::GROUP_TEXTURE => "detail",
        _ => "color",
    }
}

#[allow(
    clippy::too_many_lines,
    reason = "逐光色键对齐单张面板的基线改动与开关状态，拆开会打散同一映射"
)]
fn light_sync_items(
    document: &lumicraft_core::EditDocument,
) -> Vec<(&'static str, serde_json::Value)> {
    use lumicraft_core::{LightColorGroupKind as G, ToneCurve, light_color_keys as LCK};
    let segment = document.light_color.clone().unwrap_or_default();
    let curve_non_identity =
        |curve: &Option<ToneCurve>| curve.as_ref().is_some_and(|value| !value.is_identity());
    let mut out = Vec::new();
    for key in LCK::ALL {
        let (modified, enabled) = match key {
            LCK::LUMA_CURVE => (curve_non_identity(&segment.luma_curve), None),
            LCK::CURVE_RGB => (curve_non_identity(&document.curves.rgb), None),
            LCK::CURVE_RED => (curve_non_identity(&document.curves.red), None),
            LCK::CURVE_GREEN => (curve_non_identity(&document.curves.green), None),
            LCK::CURVE_BLUE => (curve_non_identity(&document.curves.blue), None),
            LCK::BAND_RED => (!document.color_mix.red.is_neutral(), None),
            LCK::BAND_ORANGE => (!document.color_mix.orange.is_neutral(), None),
            LCK::BAND_YELLOW => (!document.color_mix.yellow.is_neutral(), None),
            LCK::BAND_GREEN => (!document.color_mix.green.is_neutral(), None),
            LCK::BAND_CYAN => (!document.color_mix.cyan.is_neutral(), None),
            LCK::BAND_BLUE => (!document.color_mix.blue.is_neutral(), None),
            LCK::BAND_PURPLE => (!document.color_mix.purple.is_neutral(), None),
            LCK::BAND_MAGENTA => (!document.color_mix.magenta.is_neutral(), None),
            LCK::SPLIT => (
                segment
                    .split
                    .as_ref()
                    .is_some_and(|value| !value.is_neutral()),
                None,
            ),
            LCK::GRADING => (
                segment
                    .grading
                    .as_ref()
                    .is_some_and(|value| !value.is_neutral()),
                None,
            ),
            LCK::MONOCHROME => (
                segment
                    .monochrome
                    .as_ref()
                    .is_some_and(|value| !value.is_neutral()),
                None,
            ),
            LCK::GROUP_BASE_TONE => {
                let on = segment.groups.enabled(G::BaseTone);
                (!on, Some(on))
            }
            LCK::GROUP_VIBRANCE => {
                let on = segment.groups.enabled(G::VibranceSaturation);
                (!on, Some(on))
            }
            LCK::GROUP_CURVES => {
                let on = segment.groups.enabled(G::Curves);
                (!on, Some(on))
            }
            LCK::GROUP_SPLIT => {
                let on = segment.groups.enabled(G::Split);
                (!on, Some(on))
            }
            LCK::GROUP_GRADING => {
                let on = segment.groups.enabled(G::Grading);
                (!on, Some(on))
            }
            LCK::GROUP_TEXTURE => {
                let on = segment.groups.enabled(G::Texture);
                (!on, Some(on))
            }
            _ => (false, None),
        };
        let group = light_sync_group(key);
        let mut item = raw_sync_item(key, light_label(key), group, "light");
        item["modified"] = json!(modified);
        // 组暂停时保留值不会被捕获（与单张合并的 SkippedPaused 对称），标为不可用并给出原因。
        let gated = match key {
            LCK::LUMA_CURVE
            | LCK::CURVE_RGB
            | LCK::CURVE_RED
            | LCK::CURVE_GREEN
            | LCK::CURVE_BLUE => Some(G::Curves),
            LCK::BAND_RED
            | LCK::BAND_ORANGE
            | LCK::BAND_YELLOW
            | LCK::BAND_GREEN
            | LCK::BAND_CYAN
            | LCK::BAND_BLUE
            | LCK::BAND_PURPLE
            | LCK::BAND_MAGENTA
            | LCK::SPLIT => Some(G::Split),
            LCK::GRADING => Some(G::Grading),
            _ => None,
        };
        let paused = gated.is_some_and(|group| !segment.groups.enabled(group));
        if paused {
            item["available"] = json!(false);
            item["reason"] = json!("light.group_paused");
        }
        item["defaultSelected"] = json!(modified && !paused);
        if let Some(on) = enabled {
            item["enabled"] = json!(on);
        }
        out.push((group, item));
    }
    out
}

fn film_sync_label(key: &str) -> &'static str {
    use lumicraft_core::{FILM_GLOW_KEY, FILM_GRAIN_KEY, FILM_TEXTURE_KEY};
    match key {
        FILM_TEXTURE_KEY => "胶片质感",
        FILM_GRAIN_KEY => "颗粒",
        FILM_GLOW_KEY => "辉光",
        _ => "胶片效果",
    }
}

fn creative_sync_label(key: &str) -> &'static str {
    match key {
        "style.color.match" => "参考匹配",
        "style.color.gradient" => "渐变映射",
        "style.color.duotone" => "双色调",
        "style.color.selective" => "选择性留色",
        "style.color.split_tone" => "分区染色",
        "style.color.film_tone" => "胶片色调",
        "style.fx.fade" => "褪色",
        "style.fx.vignette" => "暗角",
        "style.fx.spot" => "光斑",
        "style.fx.leak" => "漏光",
        "style.fx.softFocus" => "柔焦",
        "style.fx.glow" => "光效辉光",
        _ => "风格效果",
    }
}

fn creative_item_component(
    segment: &lumicraft_core::CreativeStyleSegment,
    key: &str,
) -> Option<lumicraft_core::StyleComponent> {
    use lumicraft_core::{
        COLOR_DUOTONE_KEY, COLOR_FILM_TONE_KEY, COLOR_GRADIENT_KEY, COLOR_SELECTIVE_KEY,
        COLOR_SPLIT_TONE_KEY,
    };
    let color = segment.color.as_ref();
    let effects = segment.effects.as_ref();
    match key {
        COLOR_GRADIENT_KEY => color.and_then(|c| c.gradient.as_ref()).map(|v| v.component),
        COLOR_DUOTONE_KEY => color.and_then(|c| c.duotone.as_ref()).map(|v| v.component),
        COLOR_SELECTIVE_KEY => color
            .and_then(|c| c.selective.as_ref())
            .map(|v| v.component),
        COLOR_SPLIT_TONE_KEY => color
            .and_then(|c| c.split_tone.as_ref())
            .map(|v| v.component),
        COLOR_FILM_TONE_KEY => color
            .and_then(|c| c.film_tone.as_ref())
            .map(|v| v.component),
        "style.fx.fade" => effects.and_then(|e| e.fade.as_ref()).map(|v| v.component),
        "style.fx.vignette" => effects
            .and_then(|e| e.vignette.as_ref())
            .map(|v| v.component),
        "style.fx.spot" => effects.and_then(|e| e.spot.as_ref()).map(|v| v.component),
        "style.fx.leak" => effects.and_then(|e| e.leak.as_ref()).map(|v| v.component),
        "style.fx.softFocus" => effects
            .and_then(|e| e.soft_focus.as_ref())
            .map(|v| v.component),
        "style.fx.glow" => effects
            .and_then(|e| e.glow_ext.as_ref())
            .map(|v| v.component),
        _ => None,
    }
}

fn creative_item_present(segment: &lumicraft_core::CreativeStyleSegment, key: &str) -> bool {
    use lumicraft_core::{
        COLOR_DUOTONE_KEY, COLOR_FILM_TONE_KEY, COLOR_GRADIENT_KEY, COLOR_MATCH_KEY,
        COLOR_SELECTIVE_KEY, COLOR_SPLIT_TONE_KEY,
    };
    let color = segment.color.as_ref();
    let effects = segment.effects.as_ref();
    match key {
        COLOR_MATCH_KEY => color.and_then(|c| c.reference_match.as_ref()).is_some(),
        COLOR_GRADIENT_KEY => color.and_then(|c| c.gradient.as_ref()).is_some(),
        COLOR_DUOTONE_KEY => color.and_then(|c| c.duotone.as_ref()).is_some(),
        COLOR_SELECTIVE_KEY => color.and_then(|c| c.selective.as_ref()).is_some(),
        COLOR_SPLIT_TONE_KEY => color.and_then(|c| c.split_tone.as_ref()).is_some(),
        COLOR_FILM_TONE_KEY => color.and_then(|c| c.film_tone.as_ref()).is_some(),
        "style.fx.fade" => effects.and_then(|e| e.fade.as_ref()).is_some(),
        "style.fx.vignette" => effects.and_then(|e| e.vignette.as_ref()).is_some(),
        "style.fx.spot" => effects.and_then(|e| e.spot.as_ref()).is_some(),
        "style.fx.leak" => effects.and_then(|e| e.leak.as_ref()).is_some(),
        "style.fx.softFocus" => effects.and_then(|e| e.soft_focus.as_ref()).is_some(),
        "style.fx.glow" => effects.and_then(|e| e.glow_ext.as_ref()).is_some(),
        _ => false,
    }
}

fn style_sync_items(
    document: &lumicraft_core::EditDocument,
    lut_ok: bool,
) -> Vec<serde_json::Value> {
    use lumicraft_core::{
        COLOR_MATCH_KEY, CREATIVE_STYLE_SELECT_KEYS, CreativeStylePatch, FILM_SELECT_KEYS,
        FilmStyle,
    };
    let mut out = Vec::new();
    // V4-13：全图 LUT 以有序栈投影（旧单槽为一条）；只携带全图条目，蒙版条目跳过并说明。
    let (stack, _) = lumicraft_service::lut_stack::working_stack(document);
    let present = !stack.entries.is_empty();
    let full: Vec<&lumicraft_core::LutStackEntry> = stack
        .entries
        .iter()
        .filter(|entry| entry.mask_id.is_none())
        .collect();
    let masked_only = present && full.is_empty();
    let missing = !lut_ok
        && full
            .iter()
            .any(|entry| entry.enabled && entry.strength_percent > 0);
    let label = if full.len() > 1 {
        format!("全图 LUT 序列（{} 条）", full.len())
    } else {
        "全图 LUT".to_string()
    };
    let mut lut_item = raw_sync_item(
        lumicraft_service::patch::LUT_PATCH_KEY,
        &label,
        "style",
        "lut",
    );
    lut_item["value"] = json!(full.first().map(|entry| entry.strength_percent));
    lut_item["enabled"] = json!(present && !masked_only && full.iter().any(|entry| entry.enabled));
    lut_item["modified"] = json!(present && !masked_only);
    let (available, reason) = if masked_only {
        (false, Some("style.lut_masked"))
    } else if missing {
        (false, Some("style.lut_missing"))
    } else {
        (true, None)
    };
    lut_item["available"] = json!(available);
    lut_item["reason"] = json!(reason);
    lut_item["defaultSelected"] = json!(present && !masked_only && available);
    out.push(lut_item);

    let style = document.film_style.unwrap_or_else(FilmStyle::initial);
    let initial = FilmStyle::initial();
    for key in FILM_SELECT_KEYS {
        let (Some(current), Some(base)) = (style.component(key), initial.component(key)) else {
            continue;
        };
        let modified = current != base;
        let mut item = raw_sync_item(key, film_sync_label(key), "style", "film");
        item["value"] = json!(current.strength_percent);
        item["default"] = json!(base.strength_percent);
        item["enabled"] = json!(current.enabled);
        item["modified"] = json!(modified);
        item["defaultSelected"] = json!(modified);
        out.push(item);
    }

    if let Some(segment) = document.creative_style.as_ref() {
        for key in CREATIVE_STYLE_SELECT_KEYS {
            if !creative_item_present(segment, key) {
                continue;
            }
            let reusable = CreativeStylePatch::capture(Some(segment), &[key.to_string()]).is_some();
            let protected = key == COLOR_MATCH_KEY
                && segment
                    .color
                    .as_ref()
                    .and_then(|color| color.reference_match.as_ref())
                    .is_some_and(|matching| !matching.protect_skin_range_id.is_empty());
            let (available, reason) = if protected {
                (false, Some("style.protected"))
            } else if reusable {
                (true, None)
            } else if key == "style.fx.spot" || key == "style.fx.leak" {
                (false, Some("style.positioned"))
            } else {
                (false, Some("style.scoped"))
            };
            let mut item = raw_sync_item(key, creative_sync_label(key), "style", "creative");
            if let Some(component) = creative_item_component(segment, key) {
                item["enabled"] = json!(component.enabled);
                item["value"] = json!(component.strength_percent);
            }
            item["modified"] = json!(true);
            item["available"] = json!(available);
            item["reason"] = json!(reason);
            item["defaultSelected"] = json!(available);
            out.push(item);
        }
    }
    out
}

fn segment_sync_items(
    document: &lumicraft_core::EditDocument,
) -> Vec<(&'static str, serde_json::Value)> {
    let raw_manual = document
        .raw_develop
        .as_ref()
        .is_some_and(|raw| !raw.is_untouched());
    let mut raw_item = raw_sync_item(
        "segment.raw_develop",
        "RAW 手动显影",
        "rawDevelop",
        "segment",
    );
    raw_item["modified"] = json!(raw_manual);
    raw_item["available"] = json!(raw_manual);
    raw_item["reason"] = json!((!raw_manual).then_some("raw.no_manual"));

    let geometry_nonneutral = !document.framing.quarter_turns.is_multiple_of(4)
        || document.framing.angle_tenths != 0
        || document.crop.is_some()
        || document
            .frame_extras
            .as_ref()
            .is_some_and(|extra| !extra.is_neutral());
    let mut geometry = raw_sync_item("segment.geometry", "构图", "geometry", "segment");
    geometry["modified"] = json!(geometry_nonneutral);
    geometry["available"] = json!(geometry_nonneutral);
    geometry["reason"] = json!((!geometry_nonneutral).then_some("geometry.neutral"));
    vec![("rawDevelop", raw_item), ("geometry", geometry)]
}

fn local_sync_items(document: &lumicraft_core::EditDocument) -> Vec<serde_json::Value> {
    use lumicraft_core::ComponentGeometry;
    let Some(segment) = document.manual_masks.as_ref() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for mask in &segment.masks {
        let eligible = mask.enabled
            && mask.components.iter().any(|component| {
                component.enabled
                    && matches!(component.geometry, ComponentGeometry::Automatic { .. })
            });
        if !eligible {
            continue;
        }
        let mut item = raw_sync_item(
            &format!("local.mask.{}", mask.id),
            &mask.name,
            "local",
            "mask",
        );
        item["sourceId"] = json!(mask.id.to_string());
        item["modified"] = json!(true);
        item["combo"] = json!(false);
        item["photoScoped"] = json!(true);
        out.push(item);
    }
    out
}

fn portrait_sync_items(document: &lumicraft_core::EditDocument) -> Vec<serde_json::Value> {
    let Some(segment) = document.portrait.as_ref() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (index, entry) in segment.entries.iter().enumerate() {
        let groups = [
            (
                "texture",
                "肤质",
                entry.texture_enabled,
                entry.texture.is_neutral(),
            ),
            ("tone", "肤色", entry.tone_enabled, entry.tone.is_neutral()),
            (
                "light",
                "光影",
                entry.light_enabled,
                entry.light.is_neutral(),
            ),
        ];
        for (strength, part, group_enabled, neutral) in groups {
            let enabled = entry.enabled && group_enabled;
            let mut item = raw_sync_item(
                &format!("portrait.{}.{strength}", entry.entry_id),
                &format!("人物 {} · {part}", index + 1),
                "portrait",
                "portrait",
            );
            item["sourceId"] = json!(entry.entry_id);
            item["strength"] = json!(strength);
            item["enabled"] = json!(enabled);
            item["modified"] = json!(enabled && !neutral);
            item["available"] = json!(enabled);
            item["reason"] = json!((!enabled).then_some(if entry.enabled {
                "portrait.group_disabled"
            } else {
                "portrait.entry_disabled"
            }));
            item["combo"] = json!(false);
            item["photoScoped"] = json!(true);
            out.push(item);
        }
    }
    out
}

fn sync_candidates_for(document: &lumicraft_core::EditDocument, lut_ok: bool) -> serde_json::Value {
    use std::collections::BTreeMap;
    const GROUPS: [(&str, &str); 9] = [
        ("tone", "明暗"),
        ("color", "色彩"),
        ("curves", "曲线"),
        ("detail", "质感与锐化"),
        ("style", "风格"),
        ("rawDevelop", "RAW 显影"),
        ("geometry", "构图"),
        ("local", "局部"),
        ("portrait", "人像"),
    ];
    let mut by_group: BTreeMap<&'static str, Vec<serde_json::Value>> = BTreeMap::new();
    for (group, item) in scalar_sync_items(document) {
        by_group.entry(group).or_default().push(item);
    }
    for (group, item) in light_sync_items(document) {
        by_group.entry(group).or_default().push(item);
    }
    by_group
        .entry("style")
        .or_default()
        .extend(style_sync_items(document, lut_ok));
    for (group, item) in segment_sync_items(document) {
        by_group.entry(group).or_default().push(item);
    }
    let local = local_sync_items(document);
    if !local.is_empty() {
        by_group.entry("local").or_default().extend(local);
    }
    let portrait = portrait_sync_items(document);
    if !portrait.is_empty() {
        by_group.entry("portrait").or_default().extend(portrait);
    }
    let groups: Vec<serde_json::Value> = GROUPS
        .iter()
        .filter_map(|(id, label)| {
            let items = by_group.remove(id)?;
            (!items.is_empty()).then(|| json!({ "id": id, "label": label, "items": items }))
        })
        .collect();
    json!({ "formatVersion": 1, "groups": groups })
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumicraft_core::{
        AutoSelectKind, BandAdjust, BlendOp, ColorGrade, ComponentGeometry, CreativeStyleSegment,
        Domain, EdgeAdjust, EditDocument, FilmComponent, FilmStyle, Framing, GradientMap, HueBand,
        LensCorrectionState, LightColorGroups, LightColorSegment, ManualMask, ManualMaskSegment,
        MaskComponent, ParamKey, ParamSet, ParamValue, PortraitEntry, PortraitSegment,
        RawDevelopSegment, SourceKind, StyleComponent, StyleRange, StyleStop, ToneParams,
        WhiteBalanceBasis,
    };

    fn candidate<'a>(candidates: &'a serde_json::Value, key: &str) -> &'a serde_json::Value {
        candidates["groups"]
            .as_array()
            .expect("groups")
            .iter()
            .flat_map(|group| group["items"].as_array().expect("items"))
            .find(|item| item["key"] == key)
            .unwrap_or_else(|| panic!("missing candidate {key}"))
    }

    fn default_selected(candidates: &serde_json::Value) -> Vec<String> {
        candidates["groups"]
            .as_array()
            .expect("groups")
            .iter()
            .flat_map(|group| group["items"].as_array().expect("items"))
            .filter(|item| item["available"] == true && item["defaultSelected"] == true)
            .map(|item| item["key"].as_str().expect("key").to_string())
            .collect()
    }

    fn base_with_style() -> EditDocument {
        let mut doc = EditDocument::baseline();
        doc.global
            .insert(
                &ParamKey::new(Domain::Exposure, "ev"),
                ParamValue::F32(0.6),
                SourceKind::Ordinary,
            )
            .expect("曝光值合法");
        doc.color_mix.set(
            HueBand::Red,
            BandAdjust {
                hue_shift: 9,
                saturation: 0,
                lightness: 0,
            },
        );
        let light = LightColorSegment {
            grading: Some(lumicraft_core::ColorGrading {
                total: lumicraft_core::GradeBand {
                    saturation: 12,
                    ..Default::default()
                },
                ..Default::default()
            }),
            ..LightColorSegment::default()
        };
        doc.light_color = Some(light);
        let mut film = FilmStyle::initial();
        film.texture = FilmComponent {
            enabled: true,
            strength_percent: 55,
        };
        doc.film_style = Some(film);
        let creative = CreativeStyleSegment {
            color: Some(ColorGrade {
                gradient: Some(GradientMap {
                    component: StyleComponent {
                        enabled: true,
                        strength_percent: 40,
                    },
                    range: StyleRange::whole_image(),
                    stops: vec![
                        StyleStop {
                            position: 0,
                            color: [0, 0, 0],
                        },
                        StyleStop {
                            position: 1000,
                            color: [255, 255, 255],
                        },
                    ],
                }),
                ..Default::default()
            }),
            ..Default::default()
        };
        doc.creative_style = Some(creative);
        doc
    }

    #[test]
    fn sync_candidates_default_select_modified_global_and_reusable_style_only() {
        let mut doc = base_with_style();
        doc.framing = Framing {
            quarter_turns: 1,
            angle_tenths: 0,
        };
        let candidates = sync_candidates_for(&doc, true);
        assert_eq!(
            default_selected(&candidates),
            vec![
                "exposure.ev",
                "light.band.red",
                "light.grading",
                "style.film_texture",
                "style.color.gradient",
            ],
            "默认仅选相对基线已调且可用的全局光色与全图风格"
        );
        assert_eq!(
            candidate(&candidates, "tone.brightness")["modified"],
            json!(false)
        );
        assert_eq!(
            candidate(&candidates, "tone.brightness")["available"],
            json!(true),
            "未调标量可手动选中做复位"
        );
        assert_eq!(
            candidate(&candidates, "segment.geometry")["modified"],
            json!(true)
        );
        assert_eq!(
            candidate(&candidates, "segment.geometry")["defaultSelected"],
            json!(false),
            "构图段须主动选择"
        );
        assert_eq!(
            candidate(&candidates, "segment.raw_develop")["reason"],
            json!("raw.no_manual")
        );
        let groups: Vec<&str> = candidates["groups"]
            .as_array()
            .expect("groups")
            .iter()
            .map(|group| group["id"].as_str().expect("group id"))
            .collect();
        assert_eq!(
            groups,
            vec![
                "tone",
                "color",
                "curves",
                "detail",
                "style",
                "rawDevelop",
                "geometry"
            ],
            "按用途分组，无局部/人像候选时不显示这两组"
        );
    }

    #[test]
    fn sync_candidates_mark_paused_group_values_unavailable_and_switch_default() {
        let mut doc = base_with_style();
        let mut light = doc.light_color.clone().expect("有光色段");
        light.groups = LightColorGroups {
            split: false,
            curves: false,
            ..LightColorGroups::default()
        };
        light.luma_curve = Some(lumicraft_core::ToneCurve {
            points: vec![
                lumicraft_core::CurvePoint { x: 0, y: 0 },
                lumicraft_core::CurvePoint { x: 2048, y: 2400 },
                lumicraft_core::CurvePoint { x: 4096, y: 4096 },
            ],
            interpolation: lumicraft_core::CurveInterpolation::Linear,
        });
        doc.light_color = Some(light);
        let candidates = sync_candidates_for(&doc, true);

        let band = candidate(&candidates, "light.band.red");
        assert_eq!(band["modified"], json!(true), "保留值仍记为已调");
        assert_eq!(band["available"], json!(false));
        assert_eq!(band["reason"], json!("light.group_paused"));
        assert_eq!(band["defaultSelected"], json!(false));

        let curve = candidate(&candidates, "light.luma_curve");
        assert_eq!(curve["available"], json!(false));
        assert_eq!(curve["reason"], json!("light.group_paused"));

        let split_switch = candidate(&candidates, "light.group.split");
        assert_eq!(split_switch["enabled"], json!(false));
        assert_eq!(split_switch["modified"], json!(true));
        assert_eq!(split_switch["available"], json!(true));
        assert_eq!(split_switch["defaultSelected"], json!(true));

        let curves_switch = candidate(&candidates, "light.group.curves");
        assert_eq!(curves_switch["enabled"], json!(false));
        assert_eq!(curves_switch["defaultSelected"], json!(true));
        let enabled_switch = candidate(&candidates, "light.group.texture");
        assert_eq!(enabled_switch["enabled"], json!(true));
        assert_eq!(enabled_switch["modified"], json!(false));
        assert_eq!(enabled_switch["defaultSelected"], json!(false));
    }

    #[test]
    fn sync_candidates_include_auto_mask_and_portrait_items_single_selectable() {
        let mut doc = base_with_style();
        doc.manual_masks = Some(ManualMaskSegment::new(vec![ManualMask {
            id: 7,
            name: "主体".to_string(),
            enabled: true,
            components: vec![MaskComponent {
                id: 1,
                enabled: true,
                blend: BlendOp::Add,
                inverted: false,
                geometry: ComponentGeometry::Automatic {
                    object_id: "object-1".to_string(),
                    develop_prefix: String::new(),
                    selection: AutoSelectKind::Subject,
                    person_id: String::new(),
                    rule: String::new(),
                    rule_version: 1,
                },
            }],
            edge: EdgeAdjust::NEUTRAL,
            refine: Vec::new(),
            inverted: false,
            params: ParamSet::new(),
            boundary: None,
            protection: None,
        }]));
        let mut entry = PortraitEntry::new("e1".to_string(), "person-1".to_string());
        entry.tone = ToneParams {
            even: 0.3,
            ..ToneParams::identity()
        };
        doc.portrait = Some(PortraitSegment {
            version: lumicraft_core::PORTRAIT_SEGMENT_VERSION,
            entries: vec![entry],
        });

        let candidates = sync_candidates_for(&doc, true);
        let local = candidate(&candidates, "local.mask.7");
        assert_eq!(local["kind"], json!("mask"));
        assert_eq!(local["label"], json!("主体"));
        assert_eq!(local["sourceId"], json!("7"));
        assert_eq!(local["available"], json!(true));
        assert_eq!(local["modified"], json!(true));
        assert_eq!(local["defaultSelected"], json!(false), "局部须主动选择");
        assert_eq!(local["combo"], json!(false));
        assert_eq!(local["photoScoped"], json!(true));

        let tone = candidate(&candidates, "portrait.e1.tone");
        assert_eq!(tone["kind"], json!("portrait"));
        assert_eq!(tone["sourceId"], json!("e1"));
        assert_eq!(tone["strength"], json!("tone"));
        assert_eq!(tone["enabled"], json!(true));
        assert_eq!(tone["modified"], json!(true));
        assert_eq!(tone["available"], json!(true));
        assert_eq!(tone["defaultSelected"], json!(false), "人像须主动选择");
        let texture = candidate(&candidates, "portrait.e1.texture");
        assert_eq!(texture["modified"], json!(false), "近中性的强度不默认");
        assert_eq!(texture["available"], json!(true));

        assert!(
            !default_selected(&candidates)
                .iter()
                .any(|key| key.starts_with("local.") || key.starts_with("portrait.")),
            "局部与人像不进入默认选择"
        );
    }

    #[test]
    fn sync_candidates_style_availability_separates_reusable_positioned_and_protected() {
        let mut doc = base_with_style();
        let creative = doc.creative_style.as_mut().expect("有风格段");
        let effects = creative.effects.get_or_insert_with(Default::default);
        effects.spot = Some(lumicraft_core::LightSpot {
            component: StyleComponent {
                enabled: true,
                strength_percent: 30,
            },
            color: [255, 255, 255],
            shape: lumicraft_core::LightShape::default(),
        });
        let candidates = sync_candidates_for(&doc, true);
        let spot = candidate(&candidates, "style.fx.spot");
        assert_eq!(spot["available"], json!(false));
        assert_eq!(spot["reason"], json!("style.positioned"));
        assert_eq!(spot["defaultSelected"], json!(false));
        let gradient = candidate(&candidates, "style.color.gradient");
        assert_eq!(gradient["available"], json!(true));
        assert_eq!(gradient["enabled"], json!(true));
        assert_eq!(gradient["value"], json!(40));

        let mut raw = RawDevelopSegment::baseline_for(
            "raw-decoder",
            WhiteBalanceBasis::Estimated,
            5500.0,
            0.0,
            false,
            10,
            10,
            20,
            LensCorrectionState::NoData,
        );
        raw.overrides.sharpen = Some(40);
        doc.raw_develop = Some(raw);
        let with_raw = sync_candidates_for(&doc, true);
        let raw_item = candidate(&with_raw, "segment.raw_develop");
        assert_eq!(raw_item["available"], json!(true));
        assert_eq!(raw_item["modified"], json!(true));
        assert_eq!(raw_item["defaultSelected"], json!(false));
    }
}
