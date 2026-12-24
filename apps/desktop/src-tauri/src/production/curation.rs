// V3-06 · 选片标记与命名组图命令：只传来源身份、稳定摘要与版本引用，不上传原片字节。
use super::*;
use lumicraft_service::archive::{PhotoSetLayout, SharedFlag};
use lumicraft_service::curation_flow::{MarkRequest, MarkRequestItem};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarkItemReq {
    /// `file` / `pair` / `confirmPair`。
    kind: String,
    #[serde(default)]
    pair_id: String,
    #[serde(default)]
    photo_id: String,
    #[serde(default)]
    raw_id: String,
    #[serde(default)]
    jpeg_id: String,
    #[serde(default)]
    expected_revision: u64,
    #[serde(default)]
    expected_raw_revision: u64,
    #[serde(default)]
    expected_jpeg_revision: u64,
    flag: u8,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarkBatchReq {
    scope: String,
    #[serde(default)]
    binding_generation: u64,
    items: Vec<MarkItemReq>,
    seen: Option<(String, String)>,
}

fn decode_flag(flag: u8) -> Result<SharedFlag, String> {
    match flag {
        0 => Ok(SharedFlag::None),
        1 => Ok(SharedFlag::Picked),
        2 => Ok(SharedFlag::Selected),
        3 => Ok(SharedFlag::Rejected),
        _ => Err("invalid flag".into()),
    }
}

/// 读取当前工作区每条成员的标记与修订（按摘要索引）。
#[tauri::command]
pub async fn prod_curation_marks(
    state: State<'_, ProdState>,
    workspace_id: String,
) -> Result<serde_json::Value, String> {
    let service = Arc::clone(&state.service);
    tauri::async_runtime::spawn_blocking(move || service.curation_marks(&workspace_id))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| state.fail(e))
}

/// 一次事务写入一批标记（普通文件 + 配对共享 + 确认配对）。
#[tauri::command]
pub async fn prod_curation_apply_marks(
    state: State<'_, ProdState>,
    req: MarkBatchReq,
) -> Result<serde_json::Value, String> {
    let mut items = Vec::with_capacity(req.items.len());
    for item in &req.items {
        let flag = decode_flag(item.flag)?;
        let parsed = match item.kind.as_str() {
            "file" => MarkRequestItem::File {
                photo_id: item.photo_id.clone(),
                expected_revision: item.expected_revision,
                flag,
            },
            "pair" => MarkRequestItem::Pair {
                pair_id: item.pair_id.clone(),
                expected_revision: item.expected_revision,
                flag,
            },
            "confirmPair" => MarkRequestItem::ConfirmPair {
                raw_id: item.raw_id.clone(),
                jpeg_id: item.jpeg_id.clone(),
                expected_raw_revision: item.expected_raw_revision,
                expected_jpeg_revision: item.expected_jpeg_revision,
                flag,
            },
            _ => return Err("unknown mark kind".into()),
        };
        items.push(parsed);
    }
    let service = Arc::clone(&state.service);
    let seen = req.seen;
    let binding_generation = req.binding_generation;
    tauri::async_runtime::spawn_blocking(move || {
        let seen = seen.as_ref().map(|(id, sha)| (id.as_str(), sha.as_str()));
        service.curation_apply_marks_seen(
            &MarkRequest {
                scope: req.scope,
                binding_generation,
                items,
            },
            seen,
        )
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| state.fail(e))
}

/// 撤回某来源最近一次成功改标。
#[tauri::command]
pub fn prod_curation_undo_marks(
    state: State<'_, ProdState>,
    scope: String,
    binding_generation: Option<u64>,
) -> Result<serde_json::Value, String> {
    state
        .service
        .curation_undo_marks(&scope, binding_generation)
        .map_err(|e| state.fail(e))
}

/// V4-04/3.2：记录已确认配对的续修侧（raw/jpeg），不推进共享标记修订。
#[tauri::command]
pub fn prod_curation_record_edit_source(
    state: State<'_, ProdState>,
    workspace_id: String,
    photo_id: String,
) -> Result<serde_json::Value, String> {
    state
        .service
        .curation_record_edit_source(&workspace_id, &photo_id)
        .map_err(|e| state.fail(e))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutReq {
    #[serde(default = "default_per_page")]
    per_page: u32,
    #[serde(default = "default_aspect")]
    aspect_mode: String,
    #[serde(default = "default_ratio")]
    target_ratio: String,
}

fn default_per_page() -> u32 {
    9
}
fn default_aspect() -> String {
    "original".into()
}
fn default_ratio() -> String {
    "1:1".into()
}

impl From<LayoutReq> for PhotoSetLayout {
    fn from(req: LayoutReq) -> Self {
        Self {
            per_page: req.per_page,
            aspect_mode: req.aspect_mode,
            target_ratio: req.target_ratio,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateSetReq {
    display_name: String,
    workspace_id: String,
    #[serde(default)]
    layout: Option<LayoutReq>,
    photo_ids: Vec<String>,
}

/// 新建命名组图。
#[tauri::command]
pub async fn prod_photo_set_create(
    state: State<'_, ProdState>,
    req: CreateSetReq,
) -> Result<serde_json::Value, String> {
    let layout = req.layout.map_or_else(PhotoSetLayout::default, Into::into);
    let service = state.service.clone();
    tauri::async_runtime::spawn_blocking(move || {
        service.create_photo_set_from_workspace(
            &req.workspace_id,
            &req.display_name,
            &layout,
            &req.photo_ids,
        )
    })
    .await
    .map_err(|_| state.fail(ServiceError::Fault("photo_set.worker")))?
    .map_err(|e| state.fail(e))
}

/// 只读组图列表。
#[tauri::command]
pub fn prod_photo_set_list(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    state.service.list_photo_sets().map_err(|e| state.fail(e))
}

/// 只读组图详情。
#[tauri::command]
pub fn prod_photo_set_detail(
    state: State<'_, ProdState>,
    set_id: String,
) -> Result<serde_json::Value, String> {
    // V4-06/2.3：冷启动直接打开组图也走受保护接库；库受阻与组图不存在分别反馈。
    state.ensure_archive();
    if let Some(code) = state.archive_attach_error() {
        return Err(format!("archive.blocked:{code}"));
    }
    state
        .service
        .photo_set_detail(&set_id)
        .map_err(|e| state.fail(e))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RewriteSetReq {
    set_id: String,
    expected_revision: u64,
    display_name: String,
    #[serde(default)]
    layout: Option<LayoutReq>,
    #[serde(default)]
    last_member_id: Option<String>,
    members: Vec<serde_json::Value>,
}

/// 条件重写组图（成员/换序/布局/版本引用）。
#[tauri::command]
pub fn prod_photo_set_rewrite(
    state: State<'_, ProdState>,
    req: RewriteSetReq,
) -> Result<serde_json::Value, String> {
    let layout = req.layout.map_or_else(PhotoSetLayout::default, Into::into);
    state
        .service
        .rewrite_photo_set(
            &req.set_id,
            req.expected_revision,
            &req.display_name,
            &layout,
            req.last_member_id.as_deref(),
            &req.members,
        )
        .map_err(|e| state.fail(e))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteSetReq {
    set_id: String,
    expected_revision: u64,
}

/// 删除组图，条件写。
#[tauri::command]
pub fn prod_photo_set_delete(
    state: State<'_, ProdState>,
    req: DeleteSetReq,
) -> Result<serde_json::Value, String> {
    state
        .service
        .delete_photo_set(&req.set_id, req.expected_revision)
        .map_err(|e| state.fail(e))
}

/// 分配一个新成员 ID。
#[tauri::command]
pub fn prod_photo_set_new_member_id(state: State<'_, ProdState>) -> serde_json::Value {
    json!({ "memberId": state.service.new_photo_set_member_id() })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemberEditReq {
    set_id: String,
    member_id: String,
}

/// 从组图成员准备精修：先核对绑定，不改当前会话。
#[tauri::command]
pub fn prod_photo_set_member_edit(
    state: State<'_, ProdState>,
    req: MemberEditReq,
) -> Result<serde_json::Value, String> {
    state
        .service
        .photo_set_member_edit(&req.set_id, &req.member_id)
        .map_err(|e| state.fail(e))
}

/// 为选片清单补轻量元数据（设备/时间/编辑状态）。
#[tauri::command]
pub async fn prod_curation_metadata(
    state: State<'_, ProdState>,
    workspace_id: String,
) -> Result<serde_json::Value, String> {
    let service = Arc::clone(&state.service);
    tauri::async_runtime::spawn_blocking(move || service.curation_metadata(&workspace_id))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| state.fail(e))
}
