// FIX04 D3 · 工作区开图与组图命令：与 open_json 同组，入口由 production.rs 登记。
use super::*;

/// 开图回执的公共组装：单图与组图必须完全一致，只有 `workspace` 不同。
pub(super) fn open_json(state: &ProdState, path: &Path) -> serde_json::Value {
    let snapshot = state.service.committed();
    let mut archive = note_json(&state.service.archive_note());
    if !archive.is_object() {
        archive = json!({"kind":"detached"});
    }
    if let Some(obj) = archive.as_object_mut() {
        obj.insert(
            "attached".to_string(),
            json!(state.service.archive_attached()),
        );
        obj.insert(
            "attachError".to_string(),
            json!(state.archive_attach_error()),
        );
    }
    json!({
        "sourceId": state.service.open_info().map(|i| i.source_id).unwrap_or_default(),
        // UI03 D2/R05：当前原片的完整内容摘要（不含路径），供同步/出片确认窗固定来源身份。
        "sourceSha256": state.service.current_binding().map(|b| b.sha256).unwrap_or_default(),
        "identity": state.service.open_info().map(|i| i.identity).unwrap_or_default(),
        // 单图不显示照片栏，但导出面板仍需要组编号与当前图编号来冻结确认快照。
        "workspaceId": state.service.workspace_snapshot().map(|g| g.id).unwrap_or_default(),
        "currentPhotoId": state.service.workspace_snapshot().and_then(|g| g.current).unwrap_or_default(),
        // 激活代次替代内容摘要，成为会话、导出和手势的唯一令牌（C09 D3）。
        "activationId": state.service.activation_id(),
        "editContext": state.service.edit_context(),
        "sourceDir": path.parent().map(|p| p.to_string_lossy().to_string()),
        "fileName": state.service.workspace_snapshot().and_then(|g| {
            g.current.as_ref().and_then(|id| g.find(id).map(|e| e.name.clone()))
        }),
        "sourceKind": state.service.open_info().map_or("ordinary", |i| if i.source_kind == SourceKind::Raw { "raw" } else { "ordinary" }),
        "width": state.service.open_info().map_or(0, |i| i.effective_size.0),
        "height": state.service.open_info().map_or(0, |i| i.effective_size.1),
        "archive": archive,
        "variant": state.service.variant_info(),
        "document": state.service.document().map(|d| document_json(&d)),
        "revision": state.service.revision(),
        "renderGeneration": state.service.render_generation(),
        "snapshot": snapshot.map(|s| json!({
            "imagingId": s.imaging_id(),
            "revision": s.revision,
        })),
    })
}

/// 6.1：打开用户选定的文件。失败只回稳定码，下一次打开仍可成功。
#[tauri::command]
pub fn prod_open(state: State<'_, ProdState>, path: String) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    state
        .service
        .open(Path::new(&path))
        .map_err(|e| state.fail(e))?;
    Ok(open_json(&state, Path::new(&path)))
}

/// C09：从显式多文件或文件夹进入组图。失败不改旧组，错误为稳定码。
#[tauri::command]
pub fn prod_workspace_open(
    state: State<'_, ProdState>,
    paths: Vec<String>,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    let group = state
        .service
        .open_group(&paths)
        .map_err(|e| state.fail(e))?;
    let mut out = open_json(&state, Path::new(&paths[0]));
    out["workspace"] = group["workspace"].clone();
    Ok(out)
}

/// C09：激活同组另一张；打不开时当前图保持不变。
#[tauri::command]
pub fn prod_workspace_activate(
    state: State<'_, ProdState>,
    photo_id: String,
) -> Result<serde_json::Value, String> {
    let group = state
        .service
        .activate_photo(&photo_id)
        .map_err(|e| state.fail(e))?;
    let path = state
        .service
        .workspace_path(
            group["workspace"]["workspaceId"].as_str().unwrap_or(""),
            &photo_id,
        )
        .map_err(|e| state.fail(e))?;
    let mut out = open_json(&state, &path);
    out["workspace"] = group["workspace"].clone();
    Ok(out)
}

/// C09：浏览小图。二进制 PNG；RAW 或缺图返回稳定码，前端改用文件名占位。
#[tauri::command]
pub fn prod_workspace_thumbnail(
    state: State<'_, ProdState>,
    workspace_id: String,
    photo_id: String,
) -> Result<Response, String> {
    let (bytes, _lease) = state
        .service
        .workspace_thumbnail(&workspace_id, &photo_id)
        .map_err(|e| state.fail(e))?;
    Ok(Response::new(bytes))
}
