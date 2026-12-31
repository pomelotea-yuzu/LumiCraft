// V3-23 · 排版工作区命令。只传版式意图与稳定 ID，不上传像素、不在桥层做成像计算。
// 一次确认 = 一步修订；迟到写按修订拒绝，工作区切换/缩放只更新视图状态。
use super::*;
use lumicraft_service::{LayoutAssetKind, LayoutNavigate, LayoutOpen};
use serde::Deserialize;

fn layout_open_json(open: &LayoutOpen) -> serde_json::Value {
    serde_json::json!({
        "assetId": open.asset_id,
        "displayName": open.display_name,
        "revision": open.revision,
        "document": open.document,
        "viewState": open.view_state,
        "hasHistory": open.history.is_some(),
    })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutBlankReq {
    pub width: u32,
    pub height: u32,
    pub name: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutBuiltinReq {
    pub template_id: String,
    pub name: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutCommitReq {
    pub asset_id: String,
    pub expected_revision: u64,
    pub name: String,
    /// 整份排版文档以 typed JSON 传入；合法性由 Core `LayoutDocument::validate` 把关。
    pub document: serde_json::Value,
    #[serde(default)]
    pub view_state: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutAddFrameReq {
    pub asset_id: String,
    pub expected_revision: u64,
    pub name: String,
    pub binding: serde_json::Value,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutEmptyFrameReq {
    pub asset_id: String,
    pub expected_revision: u64,
    pub name: String,
}

#[tauri::command]
pub fn prod_layout_add_empty_frame(
    state: State<'_, ProdState>,
    req: LayoutEmptyFrameReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let (revision, node_id) = state
        .service
        .layout_add_empty_frame(&req.asset_id, req.expected_revision, &req.name)
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({ "ok": true, "revision": revision, "nodeId": node_id }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutAddPendingReq {
    pub asset_id: String,
    pub expected_revision: u64,
    pub name: String,
    pub photo: serde_json::Value,
}

fn parse_kind(kind: &str) -> Result<LayoutAssetKind, String> {
    match kind {
        "work" => Ok(LayoutAssetKind::Work),
        "template" => Ok(LayoutAssetKind::Template),
        _ => Err("layout.kind_invalid".to_string()),
    }
}

#[tauri::command]
pub fn prod_layout_create_blank(
    state: State<'_, ProdState>,
    req: LayoutBlankReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    state
        .service
        .layout_create_blank(req.width, req.height, &req.name)
        .map(|open| layout_open_json(&open))
        .map_err(|e| state.fail(e))
}

#[tauri::command]
pub fn prod_layout_create_from_template(
    state: State<'_, ProdState>,
    template_id: String,
    name: String,
    expected_revision: Option<u64>,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let result = match expected_revision {
        Some(revision) if revision > 0 => {
            state
                .service
                .layout_create_from_template_checked(&template_id, revision, &name)
        }
        _ => state
            .service
            .layout_create_from_template(&template_id, &name),
    };
    result
        .map(|open| layout_open_json(&open))
        .map_err(|e| state.fail(e))
}

/// V4-20 任务4 · 模板重命名（按期望修订追加，身份不变）。
#[tauri::command]
pub fn prod_layout_rename_template(
    state: State<'_, ProdState>,
    template_id: String,
    expected_revision: u64,
    name: String,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let revision = state
        .service
        .layout_rename_template(&template_id, expected_revision, &name)
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({ "ok": true, "revision": revision }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutTemplateThumbReq {
    pub template_id: String,
    pub long_edge: u32,
}

/// V4-20 任务4 · 个人模板清理后小图（PNG 字节；旧模板从清理后的派生场景渲染）。
#[tauri::command]
pub async fn prod_layout_template_thumbnail(
    state: State<'_, ProdState>,
    req: LayoutTemplateThumbReq,
) -> Result<tauri::ipc::Response, String> {
    let service = state.service.clone();
    let template_id = req.template_id;
    let long_edge = req.long_edge.max(1);
    let result = tauri::async_runtime::spawn_blocking(move || {
        service.layout_template_thumbnail(&template_id, long_edge)
    })
    .await
    .map_err(|e| format!("layout.thumbnail.join:{e}"))?;
    let bytes = result.map_err(|e| state.fail(e))?;
    Ok(tauri::ipc::Response::new(bytes))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutBadgeEditReq {
    pub asset_id: String,
    pub expected_revision: u64,
    pub node_id: u64,
    pub edit: serde_json::Value,
    pub name: String,
}

/// V4-20 任务4 · 编辑本机标识节点（位置/尺寸/旋转/翻转/显隐/锁定），一次确认。
#[tauri::command]
pub fn prod_layout_edit_badge(
    state: State<'_, ProdState>,
    req: LayoutBadgeEditReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let edit: lumicraft_core::BadgeEdit =
        serde_json::from_value(req.edit).map_err(|_| "layout.document_invalid".to_string())?;
    let revision = state
        .service
        .layout_edit_badge(
            &req.asset_id,
            req.expected_revision,
            req.node_id,
            &edit,
            &req.name,
        )
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({ "ok": true, "revision": revision }))
}

/// V4-19 任务2 · 随包内置模板卡（离线可选；示例小图为随包静态资源路径）。
#[tauri::command]
pub fn prod_layout_builtin_templates() -> Result<serde_json::Value, String> {
    let cards = lumicraft_service::layout_builtin::builtin_template_cards();
    serde_json::to_value(cards).map_err(|_| "layout.serialize".to_string())
}

/// V4-19 任务2 · 从随包内置模板新建独立作品（空框版式，示例素材不进新作）。
#[tauri::command]
pub fn prod_layout_create_builtin(
    state: State<'_, ProdState>,
    req: LayoutBuiltinReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    if let Some(code) = state.archive_attach_error() {
        return Err(format!("archive.blocked:{code}"));
    }
    state
        .service
        .layout_create_from_builtin(&req.template_id, &req.name)
        .map(|open| layout_open_json(&open))
        .map_err(|e| state.fail(e))
}

/// V4-19 任务4/5 · 待放栏逐条解析诊断（只读）：可否解析与稳定失联原因。
#[tauri::command]
pub fn prod_layout_pending_resolution(
    state: State<'_, ProdState>,
    asset_id: String,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let rows = state
        .service
        .layout_pending_resolution(&asset_id)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(rows).map_err(|_| "layout.serialize".to_string())
}

/// V4-19 任务5 · 已放框逐个核验（只读）：可否解析与稳定失联原因。
#[tauri::command]
pub fn prod_layout_frame_resolution(
    state: State<'_, ProdState>,
    asset_id: String,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let rows = state
        .service
        .layout_frame_resolution(&asset_id)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(rows).map_err(|_| "layout.serialize".to_string())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutRelinkReq {
    pub asset_id: String,
    /// 待放条目索引与已放框节点二选一。
    #[serde(default)]
    pub pending_index: Option<usize>,
    #[serde(default)]
    pub node_id: Option<u64>,
    pub candidate_path: String,
}

/// V4-19 任务5 · 核验重连：把同一内容身份的来源迁到候选路径（修法不变）。
#[tauri::command]
pub fn prod_layout_relink_source(
    state: State<'_, ProdState>,
    req: LayoutRelinkReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    if let Some(code) = state.archive_attach_error() {
        return Err(format!("archive.blocked:{code}"));
    }
    let revision = state
        .service
        .layout_relink_source(
            &req.asset_id,
            req.pending_index,
            req.node_id,
            std::path::Path::new(&req.candidate_path),
        )
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({ "ok": true, "revision": revision }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutReplacePendingReq {
    pub asset_id: String,
    pub expected_revision: u64,
    pub pending_index: usize,
    pub binding: serde_json::Value,
    pub name: String,
}

/// V4-19 任务5 · 显式换片：把待放条目改绑另一张已确认照片（一步确认）。
#[tauri::command]
pub fn prod_layout_replace_pending(
    state: State<'_, ProdState>,
    req: LayoutReplacePendingReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    if let Some(code) = state.archive_attach_error() {
        return Err(format!("archive.blocked:{code}"));
    }
    let binding: lumicraft_core::PhotoBinding =
        serde_json::from_value(req.binding).map_err(|_| "layout.document_invalid".to_string())?;
    let revision = state
        .service
        .layout_replace_pending(
            &req.asset_id,
            req.expected_revision,
            req.pending_index,
            &binding,
            &req.name,
        )
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({ "ok": true, "revision": revision }))
}

#[tauri::command]
pub fn prod_layout_list(
    state: State<'_, ProdState>,
    kind: String,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let kind = parse_kind(&kind)?;
    let entries = state.service.layout_list(kind).map_err(|e| state.fail(e))?;
    serde_json::to_value(entries).map_err(|_| "layout.serialize".to_string())
}

#[tauri::command]
pub fn prod_layout_open(
    state: State<'_, ProdState>,
    asset_id: String,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    if let Some(code) = state.archive_attach_error() {
        return Err(format!("archive.blocked:{code}"));
    }
    state
        .service
        .layout_open(&asset_id)
        .map(|open| layout_open_json(&open))
        .map_err(|e| state.fail(e))
}

#[tauri::command]
pub fn prod_layout_commit(
    state: State<'_, ProdState>,
    req: LayoutCommitReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let document: lumicraft_core::LayoutDocument =
        serde_json::from_value(req.document).map_err(|_| "layout.document_invalid".to_string())?;
    let revision = state
        .service
        .layout_commit_step(
            &req.asset_id,
            req.expected_revision,
            &req.name,
            &document,
            &req.view_state,
        )
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({ "ok": true, "revision": revision }))
}

#[tauri::command]
pub fn prod_layout_add_frame(
    state: State<'_, ProdState>,
    req: LayoutAddFrameReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let binding: lumicraft_core::PhotoBinding =
        serde_json::from_value(req.binding).map_err(|_| "layout.binding_invalid".to_string())?;
    let (revision, node_id) = state
        .service
        .layout_add_frame(&req.asset_id, req.expected_revision, binding, &req.name)
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({ "ok": true, "revision": revision, "nodeId": node_id }))
}

#[tauri::command]
pub fn prod_layout_add_pending(
    state: State<'_, ProdState>,
    req: LayoutAddPendingReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let photo: lumicraft_core::PendingPhoto =
        serde_json::from_value(req.photo).map_err(|_| "layout.pending_invalid".to_string())?;
    let revision = state
        .service
        .layout_add_pending(&req.asset_id, req.expected_revision, photo, &req.name)
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({ "ok": true, "revision": revision }))
}

/// 按内容身份从工作区解析待放栏条目并放入画框（冻结确切确认文档）。
#[tauri::command]
pub fn prod_layout_place_pending_by_content(
    state: State<'_, ProdState>,
    req: LayoutPlacePendingReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let revision = state
        .service
        .layout_place_pending_by_content(
            &req.asset_id,
            req.expected_revision,
            req.pending_index,
            req.node_id,
            &req.name,
        )
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({ "ok": true, "revision": revision }))
}

/// 从工作区照片读 EXIF 生成题签字段回执（只读有界文件头）。
#[tauri::command]
pub fn prod_layout_caption_receipts(
    state: State<'_, ProdState>,
    photo_id: String,
    generation: u64,
) -> Result<serde_json::Value, String> {
    let receipts = state
        .service
        .layout_caption_receipts(&photo_id, generation)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(receipts).map_err(|_| "layout.caption_serialize".to_string())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutCaptionResolveReq {
    pub asset_id: String,
    pub node_id: u64,
    pub generation: u64,
}

/// V4-20 任务2 · 题签解析回执：从来源框绑定读实际 EXIF，绑定作品/修订/来源框/绑定/代次。
#[tauri::command]
pub fn prod_layout_caption_resolve(
    state: State<'_, ProdState>,
    req: LayoutCaptionResolveReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let resolution = state
        .service
        .layout_caption_resolve(&req.asset_id, req.node_id, req.generation)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(resolution).map_err(|_| "layout.caption_serialize".to_string())
}

/// 当前工作区的「放入排版」候选（内容身份投影，不读像素）。
#[tauri::command]
pub fn prod_layout_curation_candidates(
    state: State<'_, ProdState>,
) -> Result<serde_json::Value, String> {
    let entries = state
        .service
        .layout_curation_candidates()
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::Value::Array(entries))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutAddPendingBatchReq {
    pub asset_id: String,
    pub expected_revision: u64,
    pub photos: Vec<serde_json::Value>,
    pub name: String,
}

/// 前端 camelCase → 核心 snake_case 的待放条目键名适配（文档存储仍是 snake_case）。
fn pending_photo_from_js(v: &serde_json::Value) -> Result<lumicraft_core::PendingPhoto, String> {
    let obj = v.as_object().ok_or("layout.pending_invalid")?;
    let key = |camel: &str, snake: &str| -> serde_json::Value {
        obj.get(camel)
            .or_else(|| obj.get(snake))
            .cloned()
            .unwrap_or(serde_json::Value::Null)
    };
    let take_str = |camel: &str, snake: &str| -> String {
        key(camel, snake).as_str().unwrap_or_default().to_string()
    };
    let take_u64 = |camel: &str, snake: &str| -> u64 { key(camel, snake).as_u64().unwrap_or(0) };
    Ok(lumicraft_core::PendingPhoto {
        content_id: take_str("contentId", "content_id"),
        variant_id: take_str("variantId", "variant_id"),
        revision: take_u64("revision", "revision"),
        display_name: take_str("displayName", "display_name"),
        item_id: take_str("itemId", "item_id"),
        source_photo_id: take_str("sourcePhotoId", "source_photo_id"),
        source_revision: take_u64("sourceRevision", "source_revision"),
        verified: key("verified", "verified").as_bool().unwrap_or(true),
        unavailable_reason: take_str("unavailableReason", "unavailable_reason"),
    })
}

#[tauri::command]
pub fn prod_layout_add_pending_batch(
    state: State<'_, ProdState>,
    req: LayoutAddPendingBatchReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let photos = req
        .photos
        .iter()
        .map(pending_photo_from_js)
        .collect::<Result<Vec<_>, _>>()?;
    let revision = state
        .service
        .layout_add_pending_batch(&req.asset_id, req.expected_revision, &photos, &req.name)
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({ "ok": true, "revision": revision }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutEditFrameReq {
    pub asset_id: String,
    pub expected_revision: u64,
    pub node_id: u64,
    /// 框内取景与框外变换的部分更新，合法性由 Core 校验。
    pub edit: serde_json::Value,
    pub name: String,
}

#[tauri::command]
pub fn prod_layout_edit_frame(
    state: State<'_, ProdState>,
    req: LayoutEditFrameReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let edit: lumicraft_core::FrameEdit =
        serde_json::from_value(req.edit).map_err(|_| "layout.edit_invalid".to_string())?;
    let revision = state
        .service
        .layout_edit_frame(
            &req.asset_id,
            req.expected_revision,
            req.node_id,
            &edit,
            &req.name,
        )
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({ "ok": true, "revision": revision }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutReplaceBindingReq {
    pub asset_id: String,
    pub expected_revision: u64,
    pub node_id: u64,
    /// `null` 表示清空成占位；对象为冻结的照片绑定。
    pub binding: Option<serde_json::Value>,
    pub name: String,
}

#[tauri::command]
pub fn prod_layout_replace_binding(
    state: State<'_, ProdState>,
    req: LayoutReplaceBindingReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let binding = req
        .binding
        .map(|v| {
            serde_json::from_value::<lumicraft_core::PhotoBinding>(v)
                .map_err(|_| "layout.binding_invalid".to_string())
        })
        .transpose()?;
    let revision = state
        .service
        .layout_replace_binding(
            &req.asset_id,
            req.expected_revision,
            req.node_id,
            binding,
            &req.name,
        )
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({ "ok": true, "revision": revision }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutPlacePendingReq {
    pub asset_id: String,
    pub expected_revision: u64,
    pub pending_index: usize,
    pub node_id: u64,
    pub binding: serde_json::Value,
    pub name: String,
}

#[tauri::command]
pub fn prod_layout_place_pending(
    state: State<'_, ProdState>,
    req: LayoutPlacePendingReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let binding: lumicraft_core::PhotoBinding =
        serde_json::from_value(req.binding).map_err(|_| "layout.binding_invalid".to_string())?;
    let revision = state
        .service
        .layout_place_pending(
            &req.asset_id,
            req.expected_revision,
            req.pending_index,
            req.node_id,
            binding,
            &req.name,
        )
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({ "ok": true, "revision": revision }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutSaveTemplateReq {
    pub work_id: String,
    /// V4-20：来源作品确认修订；变化时拒绝并要求刷新清单后重新确认。
    #[serde(default)]
    pub expected_work_revision: u64,
    #[serde(default)]
    pub template_id: String,
    /// V4-20：更新已有模板时的期望修订。
    #[serde(default)]
    pub expected_template_revision: u64,
    pub name: String,
    #[serde(default)]
    pub keep_badge_nodes: Vec<u64>,
    #[serde(default)]
    pub keep_nodes: Vec<u64>,
    #[serde(default)]
    pub keep_manual_overrides: Vec<(u64, usize)>,
    pub fallback_background: Option<serde_json::Value>,
}

#[tauri::command]
pub fn prod_layout_save_template(
    state: State<'_, ProdState>,
    req: LayoutSaveTemplateReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    use lumicraft_core::TemplateSaveOptions;
    let fallback = req
        .fallback_background
        .as_ref()
        .map(|v| serde_json::from_value(v.clone()))
        .transpose()
        .map_err(|_| "layout.background_invalid".to_string())?
        .unwrap_or_default();
    let options = TemplateSaveOptions {
        keep_badge_nodes: req.keep_badge_nodes,
        keep_nodes: req.keep_nodes,
        keep_manual_overrides: req.keep_manual_overrides,
        fallback_background: fallback,
    };
    let (template_id, derivation) = state
        .service
        .layout_save_as_template(
            &req.work_id,
            req.expected_work_revision,
            &req.template_id,
            req.expected_template_revision,
            &req.name,
            &options,
        )
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({
        "ok": true,
        "templateId": template_id,
        "emptiedFrames": derivation.emptied_frames,
        "removedNodes": derivation.removed_nodes,
        "clearedAutoFields": derivation.cleared_auto_fields,
        "clearedPending": derivation.cleared_pending,
        "clearedForegrounds": derivation.cleared_foregrounds,
        "clearedExtendSource": derivation.cleared_extend_source,
    }))
}

/// 另存模板前的清理预览（不写盘）：返回派生文档与逐项清理清单。
#[tauri::command]
pub fn prod_layout_preview_template(
    state: State<'_, ProdState>,
    req: LayoutSaveTemplateReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    use lumicraft_core::TemplateSaveOptions;
    let fallback = req
        .fallback_background
        .as_ref()
        .map(|v| serde_json::from_value(v.clone()))
        .transpose()
        .map_err(|_| "layout.background_invalid".to_string())?
        .unwrap_or_default();
    let options = TemplateSaveOptions {
        keep_badge_nodes: req.keep_badge_nodes,
        keep_nodes: req.keep_nodes,
        keep_manual_overrides: req.keep_manual_overrides,
        fallback_background: fallback,
    };
    let preview = state
        .service
        .layout_preview_template(
            &req.work_id,
            req.expected_work_revision,
            &req.template_id,
            req.expected_template_revision,
            &options,
        )
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(preview).map_err(|_| "layout.template_preview".to_string())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutBatchCreateReq {
    pub template_id: String,
    pub expected_template_revision: u64,
    #[serde(default)]
    pub scope: String,
    pub photos: Vec<serde_json::Value>,
}

/// V4-20 任务5 · 从单框模板与有序选片/组图范围建立持久套版草稿。
#[tauri::command]
pub fn prod_layout_batch_create(
    state: State<'_, ProdState>,
    req: LayoutBatchCreateReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let photos = req
        .photos
        .iter()
        .map(pending_photo_from_js)
        .collect::<Result<Vec<_>, _>>()?;
    let scope = if req.scope.is_empty() {
        "curation"
    } else {
        req.scope.as_str()
    };
    let draft = state
        .service
        .layout_batch_create(
            &req.template_id,
            req.expected_template_revision,
            scope,
            &photos,
        )
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(draft).map_err(|_| "layout_batch.serialize".to_string())
}

/// V4-20 任务5 · 读取套版草稿（原确认输入原样返回）。
#[tauri::command]
pub fn prod_layout_batch_open(
    state: State<'_, ProdState>,
    draft_id: String,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let draft = state
        .service
        .layout_batch_open(&draft_id)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(draft).map_err(|_| "layout_batch.serialize".to_string())
}

/// V4-20 任务5 · 列出套版草稿。
#[tauri::command]
pub fn prod_layout_batch_list(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let drafts = state
        .service
        .layout_batch_list()
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(drafts).map_err(|_| "layout_batch.serialize".to_string())
}

/// V4-20 任务5 · 按期望修订保存套版草稿。
#[tauri::command]
pub fn prod_layout_batch_save(
    state: State<'_, ProdState>,
    draft: serde_json::Value,
    expected_revision: u64,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let draft: lumicraft_core::LayoutBatchDraft =
        serde_json::from_value(draft).map_err(|_| "layout_batch.invalid".to_string())?;
    let saved = state
        .service
        .layout_batch_save(draft, expected_revision)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(saved).map_err(|_| "layout_batch.serialize".to_string())
}

/// V4-20 任务5 · 按期望修订删除套版草稿。
#[tauri::command]
pub fn prod_layout_batch_delete(
    state: State<'_, ProdState>,
    draft_id: String,
    expected_revision: u64,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let ok = state
        .service
        .layout_batch_delete(&draft_id, expected_revision)
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({ "ok": ok }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutBatchEditRowReq {
    pub draft_id: String,
    pub expected_revision: u64,
    pub row_id: String,
    pub edit: serde_json::Value,
}

/// V4-20 任务6 · 套版单行编辑：取景微调、题签覆盖、排除/恢复（保留该行其余设置）。
#[tauri::command]
pub fn prod_layout_batch_edit_row(
    state: State<'_, ProdState>,
    req: LayoutBatchEditRowReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let edit: lumicraft_service::BatchRowEdit =
        serde_json::from_value(req.edit).map_err(|_| "layout_batch.invalid".to_string())?;
    let draft = state
        .service
        .layout_batch_edit_row(&req.draft_id, req.expected_revision, &req.row_id, &edit)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(draft).map_err(|_| "layout_batch.serialize".to_string())
}

/// V4-20 任务6 · 套版单行来源重试（重新解析确切文件与修法）。
#[tauri::command]
pub fn prod_layout_batch_retry_row(
    state: State<'_, ProdState>,
    draft_id: String,
    expected_revision: u64,
    row_id: String,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let draft = state
        .service
        .layout_batch_retry_row(&draft_id, expected_revision, &row_id)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(draft).map_err(|_| "layout_batch.serialize".to_string())
}

/// V4-20 任务6 · 套版单行重连原片（字节身份一致才迁移来源并重试）。
#[tauri::command]
pub fn prod_layout_batch_relink_row(
    state: State<'_, ProdState>,
    draft_id: String,
    expected_revision: u64,
    row_id: String,
    candidate_path: String,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let draft = state
        .service
        .layout_batch_relink_row(
            &draft_id,
            expected_revision,
            &row_id,
            Path::new(&candidate_path),
        )
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(draft).map_err(|_| "layout_batch.serialize".to_string())
}

/// V4-20 任务6 · 所选行实际版式预览（PNG 字节；与整幅出片共用求值与编码）。
#[tauri::command]
pub async fn prod_layout_batch_row_preview(
    state: State<'_, ProdState>,
    draft_id: String,
    row_id: String,
    long_edge: u32,
) -> Result<tauri::ipc::Response, String> {
    let service = state.service.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        service.layout_batch_row_preview(&draft_id, &row_id, long_edge.max(1))
    })
    .await
    .map_err(|e| format!("layout_batch.preview.join:{e}"))?;
    let bytes = result.map_err(|e| state.fail(e))?;
    Ok(tauri::ipc::Response::new(bytes))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutBatchConfirmReq {
    pub draft_id: String,
    pub expected_revision: u64,
    #[serde(default)]
    pub row_ids: Vec<String>,
    #[serde(default)]
    pub name_prefix: String,
}

/// V4-20 任务7 · 生成作品：有效纳入行在一笔事务中生成独立作品并回填映射。
#[tauri::command]
pub fn prod_layout_batch_confirm(
    state: State<'_, ProdState>,
    req: LayoutBatchConfirmReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let report = state
        .service
        .layout_batch_confirm(
            &req.draft_id,
            req.expected_revision,
            &req.row_ids,
            &req.name_prefix,
        )
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(report).map_err(|_| "layout_batch.serialize".to_string())
}

/// V4-20 任务7 · 整批撤回一次套版创建（只处理创建记录，移回可再确认草稿状态）。
#[tauri::command]
pub fn prod_layout_batch_withdraw(
    state: State<'_, ProdState>,
    draft_id: String,
    expected_revision: u64,
    creation_id: String,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let report = state
        .service
        .layout_batch_withdraw(&draft_id, expected_revision, &creation_id)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(report).map_err(|_| "layout_batch.serialize".to_string())
}

/// V4-20 · 旧模板清理预览：给出清理后的可复用文档与清单（不写盘）。
#[tauri::command]
pub fn prod_layout_preview_template_cleanup(
    state: State<'_, ProdState>,
    template_id: String,
    expected_revision: u64,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let preview = state
        .service
        .layout_preview_template_cleanup(&template_id, expected_revision)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(preview).map_err(|_| "layout.template_preview".to_string())
}

/// V4-20 · 清理仍含照片引用的旧模板（期望修订追加一步）。
#[tauri::command]
pub fn prod_layout_clean_template(
    state: State<'_, ProdState>,
    template_id: String,
    expected_revision: u64,
    name: String,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let revision = state
        .service
        .layout_clean_template(&template_id, expected_revision, &name)
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({ "ok": true, "revision": revision }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutImportBadgeReq {
    pub asset_id: String,
    pub expected_revision: u64,
    /// 源图片路径（由桌面文件选择器给出；导入后不留路径）。
    pub source_path: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub name: String,
}

/// V4-20 · 导入本机标识为受管素材并加入作品（一次确认）。
#[tauri::command]
pub fn prod_layout_import_badge(
    state: State<'_, ProdState>,
    req: LayoutImportBadgeReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let transform = lumicraft_core::FrameTransform {
        x: req.x,
        y: req.y,
        width: req.width.max(1),
        height: req.height.max(1),
        ..lumicraft_core::FrameTransform::default()
    };
    let (revision, node_id) = state
        .service
        .layout_import_badge(
            &req.asset_id,
            req.expected_revision,
            Path::new(&req.source_path),
            transform,
            &req.name,
        )
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({ "ok": true, "revision": revision, "nodeId": node_id }))
}

/// V4-20 · 逐个核验作品中的本机标识（受管素材在位且内容身份一致）。
#[tauri::command]
pub fn prod_layout_badge_resolution(
    state: State<'_, ProdState>,
    asset_id: String,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let rows = state
        .service
        .layout_badge_resolution(&asset_id)
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::Value::Array(rows))
}

/// V4-20 · 从原文件恢复同一标识对象（内容身份一致才算同一对象）。
#[tauri::command]
pub fn prod_layout_restore_badge(
    state: State<'_, ProdState>,
    asset_id: String,
    node_id: u64,
    candidate_path: String,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let ok = state
        .service
        .layout_restore_badge(&asset_id, node_id, Path::new(&candidate_path))
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({ "ok": ok }))
}

#[tauri::command]
pub fn prod_layout_freeze_current(
    state: State<'_, ProdState>,
) -> Result<serde_json::Value, String> {
    state
        .service
        .layout_freeze_current_source()
        .map(|binding| serde_json::to_value(binding).unwrap_or_default())
        .map_err(|e| state.fail(e))
}

/// 写入切片设置（一步确认）。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutSetSlicesReq {
    pub asset_id: String,
    pub expected_revision: u64,
    pub rows: u32,
    pub columns: u32,
    pub gutter: u32,
    pub name: String,
}

#[tauri::command]
pub fn prod_layout_set_slices(
    state: State<'_, ProdState>,
    req: LayoutSetSlicesReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let revision = state
        .service
        .layout_set_slices(
            &req.asset_id,
            req.expected_revision,
            req.rows,
            req.columns,
            req.gutter,
            &req.name,
        )
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({ "ok": true, "revision": revision }))
}

/// 调整切片出片顺序（一步确认）。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutSetSliceOrderReq {
    pub asset_id: String,
    pub expected_revision: u64,
    pub order: Vec<u32>,
    pub name: String,
}

#[tauri::command]
pub fn prod_layout_set_slice_order(
    state: State<'_, ProdState>,
    req: LayoutSetSliceOrderReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let revision = state
        .service
        .layout_set_slice_order(&req.asset_id, req.expected_revision, &req.order, &req.name)
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({ "ok": true, "revision": revision }))
}

// ---- V3-24 · 排版工作票 ----

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutAcceptTicketReq {
    pub ticket: serde_json::Value,
    pub available: Vec<String>,
}

#[tauri::command]
pub fn prod_layout_accept_ticket(
    state: State<'_, ProdState>,
    req: LayoutAcceptTicketReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let ticket: lumicraft_service::LayoutTicket =
        serde_json::from_value(req.ticket).map_err(|_| "layout.ticket_invalid".to_string())?;
    state
        .service
        .layout_accept_ticket(&ticket, &req.available)
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({ "ok": true, "batchId": ticket.batch_id }))
}

#[tauri::command]
pub fn prod_layout_tickets(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let tickets = state
        .service
        .layout_unfinished_tickets()
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(tickets).map_err(|_| "layout.tickets_serialize".to_string())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutAdvanceTicketReq {
    pub batch_id: String,
    pub action: String,
    pub row_id: Option<String>,
    #[serde(default)]
    pub bytes: u64,
    #[serde(default)]
    pub reason: String,
}

#[tauri::command]
pub fn prod_layout_advance_ticket(
    state: State<'_, ProdState>,
    req: LayoutAdvanceTicketReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let ticket = state
        .service
        .layout_advance_ticket(
            &req.batch_id,
            &req.action,
            req.row_id.as_deref(),
            req.bytes,
            &req.reason,
        )
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(ticket).map_err(|_| "layout.ticket_serialize".to_string())
}

/// V4-20 任务10 · 应用完整切片设置（切线/裁切/留隙与行列；改行列须确认重新编号）。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutSetSliceSettingsReq {
    pub asset_id: String,
    pub expected_revision: u64,
    pub settings: serde_json::Value,
    #[serde(default)]
    pub renumber: bool,
    pub name: String,
}

#[tauri::command]
pub fn prod_layout_set_slice_settings(
    state: State<'_, ProdState>,
    req: LayoutSetSliceSettingsReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let settings: lumicraft_core::SliceSettings =
        serde_json::from_value(req.settings).map_err(|_| "layout.slices_invalid".to_string())?;
    let revision = state
        .service
        .layout_set_slice_settings(
            &req.asset_id,
            req.expected_revision,
            settings,
            req.renumber,
            &req.name,
        )
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({ "ok": true, "revision": revision }))
}

/// V4-20 任务10 · 切片预检（只读）：可行返回各片矩形与顺序；冲突返回受影响格/切线位置。
#[tauri::command]
pub fn prod_layout_slice_preflight(
    state: State<'_, ProdState>,
    asset_id: String,
    long_edge: u32,
    base_name: String,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let report = state
        .service
        .layout_slice_preflight(&asset_id, long_edge, &base_name)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(report).map_err(|_| "layout.slice_plan".to_string())
}

/// 切片出片计划预检（只读）：返回目标尺寸、矩形、顺序与命名。
#[tauri::command]
pub fn prod_layout_slice_plan(
    state: State<'_, ProdState>,
    asset_id: String,
    long_edge: u32,
    base_name: String,
) -> Result<serde_json::Value, String> {
    let plan = state
        .service
        .layout_slice_plan(&asset_id, long_edge, &base_name)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(plan).map_err(|_| "layout.slice_plan".to_string())
}

/// FIX10：只读检查当前作品实际画面（与整幅出片同求值，不写档、不改历史）。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutInspectFrameReq {
    pub asset_id: String,
    #[serde(default)]
    pub node_id: Option<u64>,
    pub long_edge: u32,
}

/// V4-11/任务11 · 只读检查当前作品实际画面（整幅场景求值）。
///
/// V4-19：改为后台执行——解码、装配与整幅求值移出交互入口，主画布预览
/// 与检查画面共用本命令；过期请求由前端按序号丢弃。
#[tauri::command]
pub async fn prod_layout_inspect_frame(
    state: State<'_, ProdState>,
    req: LayoutInspectFrameReq,
) -> Result<tauri::ipc::Response, String> {
    let service = state.service.clone();
    let asset_id = req.asset_id;
    let node_id = req.node_id;
    let long_edge = req.long_edge;
    let result = tauri::async_runtime::spawn_blocking(move || {
        service.layout_inspect_frame(&asset_id, node_id, long_edge)
    })
    .await
    .map_err(|e| format!("layout.inspect.join:{e}"))?;
    let bytes = result.map_err(|e| state.fail(e))?;
    Ok(tauri::ipc::Response::new(bytes))
}

/// V4-20 任务8 · 列出来源框可用的蒙版候选（只读）：按确切来源修法列出已确认主体覆盖
/// 与离线手绘蒙版，带覆盖预览、裁后坐标包围盒、初始位置与作品/绑定身份。
#[tauri::command]
pub fn prod_layout_foreground_candidates(
    state: State<'_, ProdState>,
    asset_id: String,
    frame_id: u64,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let list = state
        .service
        .layout_foreground_candidates(&asset_id, frame_id)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(list).map_err(|_| "layout.foreground_candidates".to_string())
}

/// V4-20 任务10 · 可见跨格前景的覆盖叠加预览（供画布切片检查与主体覆盖交叠）。
#[tauri::command]
pub fn prod_layout_foreground_overlays(
    state: State<'_, ProdState>,
    asset_id: String,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let rows = state
        .service
        .layout_foreground_overlays(&asset_id)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(rows).map_err(|_| "layout.foreground_overlay".to_string())
}

/// V4-20 任务8 · 逐个核验作品里的跨格前景（覆盖对象与映射是否仍可解释）。
#[tauri::command]
pub fn prod_layout_foreground_diagnostics(
    state: State<'_, ProdState>,
    asset_id: String,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let rows = state
        .service
        .layout_foreground_diagnostics(&asset_id)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(rows).map_err(|_| "layout.foreground_candidates".to_string())
}

/// 从来源框采用命名蒙版生成跨格前景。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutAdoptForegroundReq {
    pub asset_id: String,
    pub expected_revision: u64,
    pub source_frame_id: u64,
    pub binding: serde_json::Value,
    pub mask: serde_json::Value,
    pub shadow: Option<serde_json::Value>,
    pub name: String,
}

#[tauri::command]
pub fn prod_layout_adopt_foreground(
    state: State<'_, ProdState>,
    req: LayoutAdoptForegroundReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let binding: lumicraft_core::PhotoBinding =
        serde_json::from_value(req.binding).map_err(|_| "layout.binding_invalid".to_string())?;
    let mask: lumicraft_core::LayoutMaskRef =
        serde_json::from_value(req.mask).map_err(|_| "layout.mask_invalid".to_string())?;
    let shadow = req
        .shadow
        .as_ref()
        .map(|v| serde_json::from_value::<lumicraft_core::LayoutShadow>(v.clone()))
        .transpose()
        .map_err(|_| "layout.shadow_invalid".to_string())?;
    let (revision, node_id) = state
        .service
        .layout_adopt_foreground(
            &req.asset_id,
            req.expected_revision,
            req.source_frame_id,
            binding,
            mask,
            shadow,
            &req.name,
        )
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({ "ok": true, "revision": revision, "nodeId": node_id }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutEditForegroundReq {
    pub asset_id: String,
    pub expected_revision: u64,
    pub node_id: u64,
    pub edit: serde_json::Value,
    pub name: String,
}

#[tauri::command]
pub fn prod_layout_edit_foreground(
    state: State<'_, ProdState>,
    req: LayoutEditForegroundReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let edit: lumicraft_core::ForegroundEdit =
        serde_json::from_value(req.edit).map_err(|_| "layout.edit_invalid".to_string())?;
    let revision = state
        .service
        .layout_edit_foreground_node(
            &req.asset_id,
            req.expected_revision,
            req.node_id,
            &edit,
            &req.name,
        )
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({ "ok": true, "revision": revision }))
}

/// 首建网格：bindings 与待放栏逐项对应，reasons 为未核验/失联的稳定原因。
#[tauri::command]
pub fn prod_layout_build_grid(
    state: State<'_, ProdState>,
    req: LayoutBuildGridReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let spec: lumicraft_core::GridSpec =
        serde_json::from_value(req.spec).map_err(|_| "layout.grid_spec_invalid".to_string())?;
    let bindings = req
        .bindings
        .iter()
        .map(|v| {
            v.as_ref()
                .map(|b| serde_json::from_value::<lumicraft_core::PhotoBinding>(b.clone()))
                .transpose()
                .map_err(|_| "layout.binding_invalid".to_string())
        })
        .collect::<Result<Vec<_>, _>>()?;
    let report = state
        .service
        .layout_build_grid(
            &req.asset_id,
            req.expected_revision,
            &spec,
            &bindings,
            &req.reasons,
            &req.name,
        )
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(report).map_err(|_| "layout.grid_report".to_string())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutBuildGridReq {
    pub asset_id: String,
    pub expected_revision: u64,
    pub spec: serde_json::Value,
    /// 与待放栏逐项对应：对象为冻结绑定，null 表示未核验/失联。
    pub bindings: Vec<Option<serde_json::Value>>,
    pub reasons: Vec<String>,
    pub name: String,
}

/// 从工作区解析待放栏来源并首建网格（UI 主路径）。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutBuildGridSourceReq {
    pub asset_id: String,
    pub expected_revision: u64,
    pub rows: u32,
    pub columns: u32,
    pub margin: u32,
    pub gutter: u32,
    pub name: String,
}

#[tauri::command]
pub fn prod_layout_build_grid_from_source(
    state: State<'_, ProdState>,
    req: LayoutBuildGridSourceReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let spec = lumicraft_core::GridSpec {
        rows: req.rows,
        columns: req.columns,
        margin: req.margin,
        gutter: req.gutter,
    };
    let report = state
        .service
        .layout_build_grid_from_source(&req.asset_id, req.expected_revision, &spec, &req.name)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(report).map_err(|_| "layout.grid_report".to_string())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutRearrangeReq {
    pub asset_id: String,
    pub expected_revision: u64,
    pub node_ids: Vec<u64>,
    pub slot_transforms: Vec<serde_json::Value>,
    pub name: String,
}

#[tauri::command]
pub fn prod_layout_rearrange(
    state: State<'_, ProdState>,
    req: LayoutRearrangeReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let slots = req
        .slot_transforms
        .iter()
        .map(|v| serde_json::from_value::<lumicraft_core::FrameTransform>(v.clone()))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| "layout.transform_invalid".to_string())?;
    let revision = state
        .service
        .layout_rearrange_frames(
            &req.asset_id,
            req.expected_revision,
            &req.node_ids,
            &slots,
            &req.name,
        )
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({ "ok": true, "revision": revision }))
}

/// 撤销／重做一步：direction 取 "undo" 或 "redo"。栈空时 data 为 null。
#[tauri::command]
pub fn prod_layout_navigate(
    state: State<'_, ProdState>,
    asset_id: String,
    expected_revision: u64,
    direction: String,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let direction = match direction.as_str() {
        "undo" => LayoutNavigate::Undo,
        "redo" => LayoutNavigate::Redo,
        _ => return Err("layout.navigate_direction".to_string()),
    };
    let result = state
        .service
        .layout_navigate_history(&asset_id, expected_revision, direction)
        .map_err(|e| state.fail(e))?;
    Ok(match result {
        Some(open) => layout_open_json(&open),
        None => serde_json::Value::Null,
    })
}

#[tauri::command]
pub fn prod_layout_touch_view(
    state: State<'_, ProdState>,
    asset_id: String,
    view_state: String,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    state
        .service
        .layout_touch_view(&asset_id, &view_state)
        .map(|_| serde_json::json!({ "ok": true }))
        .map_err(|e| state.fail(e))
}

/// 文字装配：调用本机 Core Text 装配器，统一解析字形/回退/度量/换行。
/// 二进制路径由 `LUMICRAFT_CORETEXT_BIN` 注入（与 dev_bin 同套路）；未配置时
/// 返回稳定错误，桌面据此提示降级（缺字/替代字体）。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutGlyphsReq {
    pub lines: Vec<String>,
    pub font_family: String,
    pub font_size: u32,
    pub max_width: u32,
}

/// 解析 Core Text 辅助程序路径：显式注入 → 随包资源 → 开发目录（仅显式开发模式）。
fn resolve_glyphs_binary() -> Option<PathBuf> {
    lumicraft_service::resolve_coretext_binary()
}

#[tauri::command]
pub fn prod_layout_glyphs(
    state: State<'_, ProdState>,
    req: LayoutGlyphsReq,
) -> Result<serde_json::Value, String> {
    use lumicraft_service::{CoreTextAssembler, GlyphAssembleRequest, ServiceError};
    let path = resolve_glyphs_binary()
        .ok_or_else(|| ServiceError::Fault("layout_glyphs.assembler_unavailable").stable_code())?;
    let text = lumicraft_core::TextContent {
        lines: req.lines,
        font_family: req.font_family,
        font_size: req.font_size,
        ..lumicraft_core::TextContent::default()
    };
    let request = GlyphAssembleRequest::from_text(&text, req.max_width);
    let assembler = CoreTextAssembler::new(path);
    let layout = assembler
        .assemble(&request, |binary, args| {
            let output = std::process::Command::new(binary)
                .args(args)
                .output()
                .map_err(|_| ServiceError::Fault("layout_glyphs.spawn"))?;
            if !output.status.success() {
                return Err(ServiceError::Fault("layout_glyphs.assembler_failed"));
            }
            Ok(output.stdout)
        })
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(layout).map_err(|_| "layout_glyphs.serialize".to_string())
}

/// 题签预检：前端把已核验字段回执交给服务，按当前来源与代次冻结，返回可接纳状态。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutCaptionReq {
    pub caption: serde_json::Value,
    pub frame_content_id: String,
    pub generation: u64,
    pub receipts: Vec<serde_json::Value>,
    pub missing_style: Option<String>,
}

#[tauri::command]
pub fn prod_layout_caption_preflight(
    _state: State<'_, ProdState>,
    req: LayoutCaptionReq,
) -> Result<serde_json::Value, String> {
    use lumicraft_service::{CaptionFieldReceipt, CaptionResolver, freeze_caption};
    let caption: lumicraft_core::Caption =
        serde_json::from_value(req.caption).map_err(|_| "layout.caption_invalid".to_string())?;
    let mut resolver = CaptionResolver::new(req.frame_content_id);
    resolver.generation = req.generation;
    for value in &req.receipts {
        let receipt: CaptionFieldReceipt = serde_json::from_value(value.clone())
            .map_err(|_| "layout.caption_receipt_invalid".to_string())?;
        resolver.accept(receipt);
    }
    let pre = freeze_caption(&caption, &resolver, req.missing_style.as_deref());
    serde_json::to_value(pre).map_err(|_| "layout.caption_serialize".to_string())
}

#[tauri::command]
pub fn prod_layout_delete(
    state: State<'_, ProdState>,
    asset_id: String,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    state
        .service
        .layout_delete(&asset_id)
        .map(|_| serde_json::json!({ "ok": true }))
        .map_err(|e| state.fail(e))
}

// ---- V3-27 · 排版整幅出片 ----

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutExportReq {
    pub asset_id: String,
    pub target_dir: String,
    pub long_edge: u32,
    pub format: String,
    pub base_name: String,
    /// V4-20 任务11：`whole`（默认）或 `slice`；预检与接纳共用。
    #[serde(default)]
    pub mode: Option<String>,
    /// 预检确认凭证（预检后内容/目录/文件名变化即失效）。
    #[serde(default)]
    pub preflight_key: Option<String>,
    #[serde(default)]
    pub file_name: Option<String>,
    #[serde(default)]
    pub document_key: Option<String>,
    #[serde(default)]
    pub directory_key: Option<String>,
    /// 切片逐行确认的文件名（按出片顺序）。
    #[serde(default)]
    pub file_names: Option<Vec<String>>,
}

/// V4-20 任务11 · 整幅／切片出片预检（只读）：核对实际场景、目标矩形、格式、目录身份与
/// 文件名，返回确认凭证；兼容旧字段（width/height/format/fileName/sourceRefs/glyphRefs）。
#[tauri::command]
pub fn prod_layout_export_precheck(
    state: State<'_, ProdState>,
    req: LayoutExportReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let mode = req.mode.as_deref().unwrap_or("whole");
    let preflight = state
        .service
        .layout_export_preflight(
            &req.asset_id,
            Path::new(&req.target_dir),
            req.long_edge,
            &req.format,
            &req.base_name,
            mode,
        )
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(preflight).map_err(|_| "layout_export.preflight".to_string())
}

/// 整幅出片：冻结当前已确认作品、素材与字形，逐行求值编码并无覆盖发布。
///
/// 带预检凭证时按凭证核对内容、目录身份与文件名（变化则要求重新预检，不覆盖原文件）。
#[tauri::command]
pub fn prod_layout_export_start(
    state: State<'_, ProdState>,
    req: LayoutExportReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let ticket = if let Some(key) = req.preflight_key.as_deref()
        && !key.is_empty()
    {
        let confirmation = lumicraft_service::LayoutPreflightConfirmation {
            key: key.to_string(),
            file_name: req.file_name.clone().unwrap_or_default(),
            document_key: req.document_key.clone().unwrap_or_default(),
            directory_key: req.directory_key.clone().unwrap_or_default(),
            mode: req.mode.clone().unwrap_or_else(|| "whole".to_string()),
            file_names: req.file_names.clone().unwrap_or_default(),
            draft_id: String::new(),
        };
        if req.mode.as_deref() == Some("slice") {
            state
                .service
                .layout_export_freeze_slices_preflighted(
                    &req.asset_id,
                    Path::new(&req.target_dir),
                    req.long_edge,
                    &req.format,
                    &req.base_name,
                    &confirmation,
                )
                .map_err(|e| state.fail(e))?
        } else {
            state
                .service
                .layout_export_freeze_preflighted(
                    &req.asset_id,
                    Path::new(&req.target_dir),
                    req.long_edge,
                    &req.format,
                    &req.base_name,
                    &confirmation,
                )
                .map_err(|e| state.fail(e))?
        }
    } else {
        state
            .service
            .layout_export_freeze(
                &req.asset_id,
                Path::new(&req.target_dir),
                req.long_edge,
                &req.format,
                &req.base_name,
            )
            .map_err(|e| state.fail(e))?
    };
    let ticket = state
        .service
        .layout_export_run(&ticket.batch_id)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(&ticket).map_err(|_| "layout_export.serialize".to_string())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutBatchExportPreflightReq {
    pub draft_id: String,
    pub target_dir: String,
    pub long_edge: u32,
    pub format: String,
    pub base_name: String,
}

/// V4-20 任务11 · 套版草稿逐行出片预检（只读）：实际导出行、编号空位、受阻行与命名。
#[tauri::command]
pub fn prod_layout_batch_export_preflight(
    state: State<'_, ProdState>,
    req: LayoutBatchExportPreflightReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let preflight = state
        .service
        .layout_batch_export_preflight(
            &req.draft_id,
            Path::new(&req.target_dir),
            req.long_edge,
            &req.format,
            &req.base_name,
        )
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(preflight).map_err(|_| "layout_export.preflight".to_string())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutBatchExportStartReq {
    pub draft_id: String,
    pub target_dir: String,
    pub long_edge: u32,
    pub format: String,
    pub base_name: String,
    pub preflight_key: String,
    #[serde(default)]
    pub file_names: Vec<String>,
    #[serde(default)]
    pub document_key: String,
    #[serde(default)]
    pub directory_key: String,
}

/// V4-20 任务12 · 套版草稿逐行出片：按预检凭证冻结每行自己的场景并逐行写出。
#[tauri::command]
pub fn prod_layout_batch_export_start(
    state: State<'_, ProdState>,
    req: LayoutBatchExportStartReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let confirmation = lumicraft_service::LayoutPreflightConfirmation {
        key: req.preflight_key,
        file_name: String::new(),
        document_key: req.document_key,
        directory_key: req.directory_key,
        mode: "batch".to_string(),
        file_names: req.file_names,
        draft_id: req.draft_id.clone(),
    };
    let ticket = state
        .service
        .layout_export_freeze_batch_preflighted(
            &req.draft_id,
            Path::new(&req.target_dir),
            req.long_edge,
            &req.format,
            &req.base_name,
            &confirmation,
        )
        .map_err(|e| state.fail(e))?;
    let ticket = state
        .service
        .layout_export_run(&ticket.batch_id)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(&ticket).map_err(|_| "layout_export.serialize".to_string())
}

/// V4-20 任务13 · 可续停止：持久化暂停领取，未派工行回到 NotRun，已发布行不动。
#[tauri::command]
pub fn prod_layout_export_stop(
    state: State<'_, ProdState>,
    batch_id: String,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let ticket = state
        .service
        .layout_export_stop(&batch_id)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(&ticket).map_err(|_| "layout_export.serialize".to_string())
}

/// V4-20 任务13 · 任务状态（只读核对文件与发布意图，不渲染不写文件）。
#[tauri::command]
pub fn prod_layout_export_status(
    state: State<'_, ProdState>,
    batch_id: String,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let ticket = state
        .service
        .layout_export_status(&batch_id)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(&ticket).map_err(|_| "layout_export.serialize".to_string())
}

/// V4-20 任务13 · 核对并只补结算（不渲染、不写新文件）。
#[tauri::command]
pub fn prod_layout_export_reconcile(
    state: State<'_, ProdState>,
    batch_id: String,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let ticket = state
        .service
        .layout_export_reconcile(&batch_id)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(&ticket).map_err(|_| "layout_export.serialize".to_string())
}

/// V4-20 任务13 · 解除可续停止并续跑：只补未完成行，已发布行和原文件不动。
#[tauri::command]
pub fn prod_layout_export_resume(
    state: State<'_, ProdState>,
    batch_id: String,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let ticket = state
        .service
        .layout_export_resume(&batch_id)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(&ticket).map_err(|_| "layout_export.serialize".to_string())
}

/// 重开后核对并续跑未结算的排版出片票：已发布行只补结算，其余按冻结行继续。
#[tauri::command]
pub fn prod_layout_export_continue(
    state: State<'_, ProdState>,
    batch_id: String,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let ticket = state
        .service
        .layout_export_run(&batch_id)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(&ticket).map_err(|_| "layout_export.serialize".to_string())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutPlaceAutoReq {
    pub asset_id: String,
    pub expected_revision: u64,
    /// 缺省取第一条可解析的待放项。
    #[serde(default)]
    pub pending_index: Option<usize>,
    /// 当前选中的框（空框优先；已占用由界面走预览换片）。
    #[serde(default)]
    pub preferred_node_id: Option<u64>,
    pub name: String,
}

/// V4-19 任务6 · 「放入照片」自动落位：优先空框 → 第一个空框 → 错开新建框。
#[tauri::command]
pub fn prod_layout_place_auto(
    state: State<'_, ProdState>,
    req: LayoutPlaceAutoReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    if let Some(code) = state.archive_attach_error() {
        return Err(format!("archive.blocked:{code}"));
    }
    let report = state
        .service
        .layout_place_auto(
            &req.asset_id,
            req.expected_revision,
            req.pending_index,
            req.preferred_node_id,
            &req.name,
        )
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({
        "ok": true,
        "frameId": report.frame_id,
        "createdFrame": report.created_frame,
    }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutReplaceFromPendingReq {
    pub asset_id: String,
    pub expected_revision: u64,
    pub pending_index: usize,
    pub node_id: u64,
    pub name: String,
}

/// V4-19 任务6 · 指定框预览换片（预览确认后调用）：保留外框、样式与蒙版。
#[tauri::command]
pub fn prod_layout_replace_frame_from_pending(
    state: State<'_, ProdState>,
    req: LayoutReplaceFromPendingReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    if let Some(code) = state.archive_attach_error() {
        return Err(format!("archive.blocked:{code}"));
    }
    let revision = state
        .service
        .layout_replace_frame_from_pending(
            &req.asset_id,
            req.expected_revision,
            req.pending_index,
            req.node_id,
            &req.name,
        )
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({ "ok": true, "revision": revision }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutTextEditReq {
    pub asset_id: String,
    pub expected_revision: u64,
    pub node_id: u64,
    pub edit: serde_json::Value,
    pub name: String,
}

/// V4-19 任务9 · 编辑文字节点（内容/样式/位置），一次确认。
#[tauri::command]
pub fn prod_layout_edit_text(
    state: State<'_, ProdState>,
    req: LayoutTextEditReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    if let Some(code) = state.archive_attach_error() {
        return Err(format!("archive.blocked:{code}"));
    }
    let edit: lumicraft_core::TextEdit =
        serde_json::from_value(req.edit).map_err(|_| "layout.document_invalid".to_string())?;
    let revision = state
        .service
        .layout_edit_text(
            &req.asset_id,
            req.expected_revision,
            req.node_id,
            &edit,
            &req.name,
        )
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({ "ok": true, "revision": revision }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutShapeEditReq {
    pub asset_id: String,
    pub expected_revision: u64,
    pub node_id: u64,
    pub edit: serde_json::Value,
    pub name: String,
}

/// V4-19 任务9 · 编辑形状节点（种类/填充/描边/位置/显隐），一次确认。
#[tauri::command]
pub fn prod_layout_edit_shape(
    state: State<'_, ProdState>,
    req: LayoutShapeEditReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    if let Some(code) = state.archive_attach_error() {
        return Err(format!("archive.blocked:{code}"));
    }
    let edit: lumicraft_core::ShapeEdit =
        serde_json::from_value(req.edit).map_err(|_| "layout.document_invalid".to_string())?;
    let revision = state
        .service
        .layout_edit_shape(
            &req.asset_id,
            req.expected_revision,
            req.node_id,
            &edit,
            &req.name,
        )
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({ "ok": true, "revision": revision }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutAddShapeReq {
    pub asset_id: String,
    pub expected_revision: u64,
    pub kind: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub fill_color: Option<String>,
    pub stroke_color: Option<String>,
    pub stroke_permille: u16,
    pub name: String,
}

/// V4-19 任务9 · 加入基础装饰形状（矩形/椭圆/线条），一次确认。
#[tauri::command]
pub fn prod_layout_add_shape(
    state: State<'_, ProdState>,
    req: LayoutAddShapeReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    if let Some(code) = state.archive_attach_error() {
        return Err(format!("archive.blocked:{code}"));
    }
    let kind = match req.kind.as_str() {
        "rect" | "Rect" => lumicraft_core::ShapeKind::Rect,
        "ellipse" | "Ellipse" => lumicraft_core::ShapeKind::Ellipse,
        "line" | "Line" => lumicraft_core::ShapeKind::Line,
        _ => return Err("layout.shape_kind".to_string()),
    };
    let fill = req.fill_color.as_deref().map(hex_to_linear_rgb);
    let stroke = req.stroke_color.as_deref().map(hex_to_linear_rgb);
    let transform = lumicraft_core::FrameTransform {
        x: req.x,
        y: req.y,
        width: req.width,
        height: req.height,
        ..lumicraft_core::FrameTransform::default()
    };
    let (revision, node_id) = state
        .service
        .layout_add_shape(
            &req.asset_id,
            req.expected_revision,
            kind,
            transform,
            fill,
            stroke,
            req.stroke_permille,
            &req.name,
        )
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({ "ok": true, "revision": revision, "nodeId": node_id }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutAddCaptionReq {
    pub asset_id: String,
    pub expected_revision: u64,
    pub source_frame_id: u64,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub name: String,
}

/// V4-20 任务1 · 从指定来源画框加入拍摄信息题签，一次确认。
#[tauri::command]
pub fn prod_layout_add_caption(
    state: State<'_, ProdState>,
    req: LayoutAddCaptionReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    if let Some(code) = state.archive_attach_error() {
        return Err(format!("archive.blocked:{code}"));
    }
    let transform = lumicraft_core::FrameTransform {
        x: req.x,
        y: req.y,
        width: req.width,
        height: req.height,
        ..lumicraft_core::FrameTransform::default()
    };
    let (revision, node_id) = state
        .service
        .layout_add_caption(
            &req.asset_id,
            req.expected_revision,
            req.source_frame_id,
            transform,
            &req.name,
        )
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({ "ok": true, "revision": revision, "nodeId": node_id }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutCaptionEditReq {
    pub asset_id: String,
    pub expected_revision: u64,
    pub node_id: u64,
    pub edit: serde_json::Value,
    pub name: String,
}

/// V4-20 任务1 · 编辑题签（来源框/字段/样式/缺失策略/位置），一次确认。
#[tauri::command]
pub fn prod_layout_edit_caption(
    state: State<'_, ProdState>,
    req: LayoutCaptionEditReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    if let Some(code) = state.archive_attach_error() {
        return Err(format!("archive.blocked:{code}"));
    }
    let edit: lumicraft_core::CaptionEdit =
        serde_json::from_value(req.edit).map_err(|_| "layout.document_invalid".to_string())?;
    let revision = state
        .service
        .layout_edit_caption(
            &req.asset_id,
            req.expected_revision,
            req.node_id,
            &edit,
            &req.name,
        )
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({ "ok": true, "revision": revision }))
}

/// 十六进制颜色（#rrggbb）→ 线性 RGB。非法输入回退黑色。
fn hex_to_linear_rgb(hex: &str) -> lumicraft_core::LinearRgb {
    let text = hex.trim().trim_start_matches('#');
    if text.len() != 6 {
        return lumicraft_core::LinearRgb {
            r: 0.0,
            g: 0.0,
            b: 0.0,
        };
    }
    let value = |range: std::ops::Range<usize>| -> f32 {
        u8::from_str_radix(&text[range], 16)
            .map(f32::from)
            .unwrap_or(0.0)
            / 255.0
    };
    let srgb_to_linear = |c: f32| -> f32 {
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    lumicraft_core::LinearRgb {
        r: srgb_to_linear(value(0..2)),
        g: srgb_to_linear(value(2..4)),
        b: srgb_to_linear(value(4..6)),
    }
}

#[cfg(test)]
mod camel_case_pending_tests {
    use super::pending_photo_from_js;

    #[test]
    fn camel_case_js_keys_map_to_core_fields() {
        let v = serde_json::json!({
            "contentId": "abc123",
            "variantId": "",
            "revision": 0,
            "displayName": "山景",
            "sourcePhotoId": "p1",
            "sourceRevision": 0,
            "verified": true,
            "unavailableReason": ""
        });
        let photo = pending_photo_from_js(&v).unwrap();
        assert_eq!(photo.content_id, "abc123");
        assert_eq!(photo.display_name, "山景");
        assert_eq!(photo.source_photo_id, "p1");
        assert!(photo.verified);
        // snake_case 输入同样兼容（Rust 侧直传）。
        let v2 = serde_json::json!({
            "content_id": "def456",
            "variant_id": "v1",
            "revision": 2,
            "display_name": "乙",
            "item_id": "p1:v1:2",
            "source_photo_id": "p1",
            "source_revision": 2,
            "verified": false,
            "unavailable_reason": "layout.source_missing"
        });
        let photo2 = pending_photo_from_js(&v2).unwrap();
        assert_eq!(photo2.content_id, "def456");
        assert_eq!(photo2.variant_id, "v1");
        assert_eq!(photo2.source_revision, 2);
        assert!(!photo2.verified);
        assert_eq!(photo2.unavailable_reason, "layout.source_missing");
    }
}
