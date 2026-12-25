// FIX04 D3 · 工作区开图与组图命令：与 open_json 同组，入口由 production.rs 登记。
use super::*;

/// V4-12：把 EXIF 有理数换成可展示的数值；分母为 0 视为缺失。
fn ratio_value(ratio: Option<lumicraft_io::exif::Rational>) -> Option<f64> {
    ratio
        .filter(|value| value.denominator != 0)
        .map(|value| f64::from(value.numerator) / f64::from(value.denominator))
}

/// 开图回执的公共组装：单图与组图必须完全一致，只有 `workspace` 不同。
pub(crate) fn open_json(state: &ProdState, path: &Path) -> serde_json::Value {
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
        // V3-03/3.1：「文件与色彩」详情——声明/实际解释/位深/动态范围/工作空间。
        "hdrSource": state.service.hdr_source_renditions().map(|(hdr, sdr)| json!({"hdr": hdr, "sdr": sdr})),
        "colorInfo": state.service.open_info().map(|i| json!({
            "container": i.color_info.container,
            "bitDepth": i.color_info.bit_depth,
            "dynamicRange": i.color_info.dynamic_range,
            "declared": i.color_info.declared,
            "effective": i.color_info.effective,
            "workingSpace": i.color_info.working_space,
        })),
        // V3-04：RAW 显影来源、白平衡依据、逐片可调项与系统初值（普通图为 null）。
        // 前端据此显示实际解码器、受限原因与"本片初值"，不按扩展名猜测能力。
        "developInfo": state.service.open_info().and_then(|i| i.develop_info).map(|d| json!({
            "decoder": d.decoder,
            "wbBasis": match d.wb_basis {
                lumicraft_core::WhiteBalanceBasis::AsShot => "as_shot",
                lumicraft_core::WhiteBalanceBasis::Estimated => "estimated",
            },
            "neutralTemperatureK": d.neutral_temperature_k,
            "highlightRecoverySupported": d.highlight_recovery_supported,
            "luminanceDenoiseSupported": d.luminance_denoise_supported,
            "colorDenoiseSupported": d.color_denoise_supported,
            "sharpenSupported": d.sharpen_supported,
            "lensCorrectionSupported": d.lens_correction_supported,
            "lensCorrectionBasis": match d.lens_correction_state {
                lumicraft_core::LensCorrectionState::Independent => "independent",
                lumicraft_core::LensCorrectionState::SystemLinked => "systemLinked",
                lumicraft_core::LensCorrectionState::AlreadyApplied => "alreadyApplied",
                lumicraft_core::LensCorrectionState::NoData => "missingData",
                lumicraft_core::LensCorrectionState::Unknown => "unknown",
            },
            "lateralCaSupported": d.lateral_ca_supported,
            "highlightRecoveryDefault": d.highlight_recovery_default,
            "luminanceDenoiseDefault": d.luminance_denoise_default,
            "colorDenoiseDefault": d.color_denoise_default,
            "sharpenDefault": d.sharpen_default,
            "camera": d.camera,
            "lensModel": d.lens_model,
            "shooting": {
                "exposureSeconds": ratio_value(d.shooting.exposure_time),
                "fNumber": ratio_value(d.shooting.f_number),
                "iso": d.shooting.iso,
                "focalLengthMm": ratio_value(d.shooting.focal_length),
            },
        })),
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

/// C09 / C22：从显式多文件或文件夹进入组图。失败不改旧组，错误为稳定码。
///
/// `source` 取 `single` / `files` / `directory`，决定本次星标初值：只有 `files`
/// （手选多张）按去重入组条目打星。缺省按 `directory` 兼容旧调用。
#[tauri::command]
pub fn prod_workspace_open(
    state: State<'_, ProdState>,
    paths: Vec<String>,
    source: Option<String>,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    let open_source = match source.as_deref() {
        Some("files") => lumicraft_service::OpenSource::Files,
        Some("single") => lumicraft_service::OpenSource::Single,
        _ => lumicraft_service::OpenSource::Directory,
    };
    let group = state
        .service
        .open_group_with_source(&paths, open_source)
        .map_err(|e| state.fail(e))?;
    let mut out = open_json(&state, Path::new(&paths[0]));
    out["workspace"] = group["workspace"].clone();
    Ok(out)
}

/// V3-05/2.1：接纳浏览清单，不激活首张、不建编辑记录。返回清单、计数与扫描代次；
/// 用户随后以 `prod_workspace_activate` 从清单正式进修图。
#[tauri::command]
pub fn prod_browse_open(
    state: State<'_, ProdState>,
    paths: Vec<String>,
    source: Option<String>,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    let open_source = match source.as_deref() {
        Some("files") => lumicraft_service::OpenSource::Files,
        Some("single") => lumicraft_service::OpenSource::Single,
        _ => lumicraft_service::OpenSource::Directory,
    };
    state
        .service
        .accept_browse(&paths, open_source)
        .map_err(|e| state.fail(e))
}

/// V3-05/2.1：按页取浏览清单成员；代次不符由服务拒绝。
#[tauri::command]
pub fn prod_browse_page(
    state: State<'_, ProdState>,
    workspace_id: String,
    scan_generation: u64,
    offset: usize,
    limit: usize,
) -> Result<serde_json::Value, String> {
    state
        .service
        .browse_page(&workspace_id, scan_generation, offset, limit)
        .map_err(|e| state.fail(e))
}

/// V3-05/3.1：按当前浏览清单计算自动配对建议（只读，不改会话、不写存档）。
#[tauri::command]
pub async fn prod_browse_pairs(
    state: State<'_, ProdState>,
    workspace_id: String,
) -> Result<serde_json::Value, String> {
    let service = Arc::clone(&state.service);
    tauri::async_runtime::spawn_blocking(move || service.browse_pair_suggestions(&workspace_id))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| state.fail(e))
}

/// C22 D1：给同组一张照片打星／取消星标。前台带 `(workspaceId, starGeneration)`，
/// 过期回执由服务按代次拒绝，不覆盖新状态。
#[tauri::command]
pub fn prod_workspace_star(
    state: State<'_, ProdState>,
    workspace_id: String,
    photo_id: String,
    starred: bool,
    expected_generation: u64,
) -> Result<serde_json::Value, String> {
    state
        .service
        .set_workspace_star(&workspace_id, &photo_id, starred, expected_generation)
        .map_err(|e| state.fail(e))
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

/// V4-07/2.6：比较格「用这张续修」的组内激活，离页后核对实际文件与显示的保存版本。
#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivateVerifiedReq {
    pub workspace_id: String,
    pub binding_generation: u64,
    pub photo_id: String,
    #[serde(default)]
    pub expected_sha256: Option<String>,
    #[serde(default)]
    pub variant_id: Option<String>,
    #[serde(default)]
    pub revision_token: Option<String>,
}

#[tauri::command]
pub fn prod_workspace_activate_verified(
    state: State<'_, ProdState>,
    req: ActivateVerifiedReq,
) -> Result<serde_json::Value, String> {
    let group = state
        .service
        .activate_photo_verified(
            &req.photo_id,
            Some(&lumicraft_service::ExpectedBrowseVariant {
                variant_id: req.variant_id.unwrap_or_default(),
                revision_token: req.revision_token,
                sha256: req.expected_sha256,
            }),
        )
        .map_err(|e| state.fail(e))?;
    if group["workspace"]["workspaceId"].as_str() != Some(req.workspace_id.as_str())
        || group["workspace"]["bindingGeneration"].as_u64() != Some(req.binding_generation)
    {
        return Err(state.fail(lumicraft_service::ServiceError::Stale("compare.workspace")));
    }
    let path = state
        .service
        .workspace_path(
            group["workspace"]["workspaceId"].as_str().unwrap_or(""),
            &req.photo_id,
        )
        .map_err(|e| state.fail(e))?;
    let mut out = open_json(&state, &path);
    out["workspace"] = group["workspace"].clone();
    Ok(out)
}

/// C09：浏览小图。二进制 PNG；RAW 或缺图返回稳定码，前端改用文件名占位。
/// V4-04/3.4：读片、解码与 PNG 编码在后台阻塞任务执行，不挡住窗口滚动与换来源。
#[tauri::command]
pub async fn prod_workspace_thumbnail(
    state: State<'_, ProdState>,
    workspace_id: String,
    photo_id: String,
) -> Result<tauri::ipc::Response, String> {
    let service = Arc::clone(&state.service);
    let (bytes, _lease) = tauri::async_runtime::spawn_blocking(move || {
        service.workspace_thumbnail(&workspace_id, &photo_id)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| state.fail(e))?;
    Ok(tauri::ipc::Response::new(bytes))
}
