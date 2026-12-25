// FIX04 D3 · 导出命令与目标/会话核对：不触碰 FIX03 的执行链。
use super::*;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportReq {
    pub output_name: String,
    /// "png" | "jpeg"
    pub format: String,
    /// 打开文件对话框之前记下的会话身份（原片 sha256）。迟到对话框不得替另一张照片接纳。
    pub session: String,
    /// C26：对话框之前已确认的原片绑定、方案与不可复用修订。缺一不可，不回读实时值补齐。
    pub expected_binding: String,
    pub activation: u64,
    pub variant_id: String,
    pub revision: u64,
    pub revision_token: String,
    /// 原生"另存为"返回的绝对路径；为空时落进默认导出目录（供自动化复跑）。
    #[serde(default)]
    pub target_path: Option<String>,
}

/// 导出目标的唯一解析入口：原生对话框给了绝对路径就用它，否则落进默认导出目录。
/// 用户在对话框里改名会改掉扩展名，这里要求扩展名与所选格式一致，避免"选的是 PNG
/// 却写出一个 `.jpg` 名字"的歧义文件。
pub(super) fn resolve_export_target(
    req: &ExportReq,
    format: OutputFormat,
    default_dir: &Path,
) -> Result<PathBuf, ServiceError> {
    let chosen = req.target_path.as_deref().unwrap_or_default();
    let target = if chosen.is_empty() {
        default_dir.join(format!(
            "{}.{}",
            sanitize_name(&req.output_name),
            format.extension()
        ))
    } else {
        let path = PathBuf::from(chosen);
        if !path.is_absolute() {
            return Err(ServiceError::Fault("target_not_absolute"));
        }
        let suffix = path
            .extension()
            .map(|s| s.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let accepted: &[&str] = match format {
            OutputFormat::Png => &["png"],
            OutputFormat::Jpeg => &["jpg", "jpeg"],
            OutputFormat::Tiff => &["tiff", "tif"],
            OutputFormat::Heic => &["heic"],
            OutputFormat::Webp => &["webp"],
            OutputFormat::Avif => &["avif"],
            OutputFormat::Heif10 => &["heic"],
        };
        if !accepted.contains(&suffix.as_str()) {
            return Err(ServiceError::Fault("target_format_mismatch"));
        }
        path
    };
    Ok(target)
}

/// 会话令牌先对：迟到的文件对话框不能替另一张照片接纳（设计 §1、W06）。
/// T30 把判定提成纯函数：壳层拒绝与服务层接纳点复核共用同一语义。
/// C09 D3：导出令牌只认 activation_id。内容身份 A→B→A 会复用，不能当会话令牌。
pub(super) fn export_session_guard(
    current: Option<&str>,
    req_session: &str,
) -> Result<(), ServiceError> {
    let Some(activation) = current else {
        return Err(ServiceError::NoSession);
    };
    if req_session != activation {
        return Err(ServiceError::Stale("export_session"));
    }
    Ok(())
}

/// 6.1：单张后台导出。成功发布前可由 6.2 的取消入口打断。
#[tauri::command]
pub fn prod_export(
    app: AppHandle,
    state: State<'_, ProdState>,
    req: ExportReq,
) -> Result<u64, String> {
    let activation = state.service.activation_id().to_string();
    export_session_guard(Some(&activation), &req.session).map_err(|e| state.fail(e))?;
    let actual = state
        .service
        .current_binding()
        .ok_or_else(|| state.fail(ServiceError::Fault("archive.detached")))?;
    let expected = lumicraft_service::archive::SourceBinding::new(
        actual.canonical_path.clone(),
        req.expected_binding.clone(),
    );
    let format = match req.format.as_str() {
        "png" => OutputFormat::Png,
        "jpeg" | "jpg" => OutputFormat::Jpeg,
        "tiff" | "tif" => OutputFormat::Tiff,
        "heic" => OutputFormat::Heic,
        "heif10" => OutputFormat::Heif10,
        "webp" => OutputFormat::Webp,
        "avif" => OutputFormat::Avif,
        _ => return Err(state.fail(ServiceError::Fault("unsupported_format"))),
    };
    let target =
        resolve_export_target(&req, format, &state.export_dir).map_err(|e| state.fail(e))?;
    let task = match state
        .service
        .submit_export_checked(
            ExportSpec {
                snapshot: state
                    .service
                    .committed()
                    .ok_or_else(|| state.fail(ServiceError::NotCommitted))?,
                format,
                target,
                encode: None,
            },
            &expected,
            req.activation,
            &req.variant_id,
            req.revision,
            &req.revision_token,
        )
        .map_err(|e| state.fail(e))?
    {
        ExportStart::Accepted(task) => task,
        ExportStart::Busy => return Err(state.fail(ServiceError::Busy("export"))),
    };
    let service = Arc::clone(&state.service);
    let log_dir = state.log_dir.clone();
    let task_id = task.id;
    tauri::async_runtime::spawn(async move {
        let started = Instant::now();
        let result = service.run_export(task_id);
        let ms = started.elapsed().as_millis() as u64;
        let (status, detail) = match &result {
            Ok(report) => (
                "done",
                report
                    .published
                    .file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default(),
            ),
            Err(error) => ("failed", error.stable_code()),
        };
        let _ = append_line(
            &log_dir,
            "production.jsonl",
            &json!({
                "event": "export", "taskId": task_id, "status": status,
                "source": result.as_ref().map(|r| r.source_label.clone()).unwrap_or_default(),
                "detail": detail, "ms": ms,
                "memoryScope": lumicraft_service::MEMORY_BOUNDARY,
            })
            .to_string(),
        );
        let _ = app.emit(
            "prod-export",
            json!({ "taskId": task_id, "status": status, "detail": detail, "ms": ms }),
        );
    });
    Ok(task_id)
}

#[tauri::command]
pub fn prod_cancel_export(state: State<'_, ProdState>, task_id: u64) -> String {
    match state.service.cancel_export(task_id) {
        CancelOutcome::Pending => "pending".to_string(),
        CancelOutcome::TooLate => "too-late".to_string(),
        CancelOutcome::Unknown => "unknown".to_string(),
    }
}

/// FIX05：准备只读逐图确认清单。只给定位与意图，不给源路径或身份。
#[tauri::command]
pub fn prod_export_manifest(
    state: State<'_, ProdState>,
    req: lumicraft_service::export_manifest::ExportManifestRequest,
) -> Result<serde_json::Value, String> {
    let manifest = state
        .service
        .prepare_desktop_export_manifest(&req)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(manifest).map_err(|_| state.fail(ServiceError::Fault("manifest.wire")))
}

/// FIX05：作废所指代次及更旧的准备；已接纳批次不受影响。
#[tauri::command]
pub fn prod_export_manifest_cancel(state: State<'_, ProdState>, intent: u64) {
    state.service.cancel_export_manifest(intent);
}

#[tauri::command]
pub async fn prod_export_preflight(
    state: State<'_, ProdState>,
    req: lumicraft_service::batch_export::BatchExportRequest,
    output: lumicraft_service::export_finish::OutputOptions,
    named_set: Option<lumicraft_service::export_preflight::NamedExportSet>,
) -> Result<lumicraft_service::export_preflight::ExportReview, String> {
    let service = state.service.clone();
    tauri::async_runtime::spawn_blocking(move || {
        service.prepare_output_review(&req, &output, named_set.as_ref())
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(|error| state.fail(error))
}

#[tauri::command]
pub fn prod_export_capabilities() -> serde_json::Value {
    serde_json::Value::Array(lumicraft_io::output_spec::capabilities().iter().map(|cap| {
        json!({
            "format": cap.format, "depths": cap.depths, "colors": cap.colors,
            "backgrounds": cap.backgrounds, "quality": cap.quality, "compression": cap.compression,
            "exif": cap.exif_write, "note": cap.note,
            "hdr": cap.format.is_hdr(),
            "available": lumicraft_io::output_spec::encoder_available(cap.format),
        })
    }).collect())
}

#[tauri::command]
#[allow(
    clippy::too_many_arguments,
    reason = "each IPC field maps directly to the service row preview"
)]
pub async fn prod_export_row_preview(
    state: State<'_, ProdState>,
    manifest_id: Option<u64>,
    photo_id: String,
    revision: u64,
    size: lumicraft_service::batch_export::OutputSize,
    output: lumicraft_service::export_finish::OutputOptions,
    named_set: Option<lumicraft_service::export_preflight::NamedExportSet>,
    view: lumicraft_service::export_preflight::PreviewView,
    native_key: Option<String>,
    tag: Option<String>,
) -> Result<tauri::ipc::Response, String> {
    let service = state.service.clone();
    let diagnostics_store = Arc::clone(&state.diagnostics);
    let tag_key = tag.clone().unwrap_or_default();
    let (packet, native) = tauri::async_runtime::spawn_blocking(move || {
        let preview = service.preview_output_row(
            manifest_id,
            &photo_id,
            revision,
            size,
            &output,
            view,
            named_set.as_ref(),
        )?;
        let png = lumicraft_io::encode_png_with(&preview.pixels, preview.color, 3)?;
        let mut meta = serde_json::to_value(&preview.identity)
            .map_err(|_| ServiceError::Fault("export.preview.identity"))?;
        if !tag_key.is_empty()
            && (preview.diagnostics.is_some()
                || preview.target_stats.is_some()
                || preview.sample.is_some())
        {
            let stats = preview.diagnostics.as_ref().map(|mask| mask.stats.clone());
            let mask = preview
                .diagnostics
                .as_ref()
                .map(|mask| mask.mask.clone())
                .unwrap_or_default();
            let entry = super::diagnostics::DiagnosticEntry {
                meta: json!({
                    "key": tag_key.clone(),
                    "tag": tag_key.clone(),
                    "photoId": preview.identity.photo_id,
                    "rowKey": preview.identity.row_key,
                    "revision": preview.identity.revision,
                    "format": preview.identity.format,
                    "size": preview.identity.size,
                    "view": preview.identity.view,
                    "region": preview.identity.region,
                    "clip": preview.identity.clip,
                    "displayGeneration": preview.identity.display_generation,
                    "stats": stats,
                    "targetStats": preview.target_stats,
                    "sample": preview.sample,
                }),
                mask,
            };
            diagnostics_store.store(tag_key.clone(), entry);
        }
        if let Some(tag) = tag {
            meta["tag"] = serde_json::Value::String(tag);
        }
        let meta_bytes = serde_json::to_vec(&meta)
            .map_err(|_| ServiceError::Fault("export.preview.identity"))?;
        let meta_len = u32::try_from(meta_bytes.len())
            .map_err(|_| ServiceError::Budget("export.preview.identity"))?;
        let mut packet = Vec::with_capacity(4 + meta_bytes.len() + 8 + png.len());
        packet.extend(meta_len.to_le_bytes());
        packet.extend(meta_bytes);
        packet.extend(preview.dimensions.0.to_le_bytes());
        packet.extend(preview.dimensions.1.to_le_bytes());
        packet.extend(png);
        Ok((packet, preview.edr_pixels))
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(|error| state.fail(error))?;
    if let (Some(key), Some(pixels)) = (native_key, native) {
        state
            .edr_frame
            .store(key, super::edr::EdrFrame::Pixels(pixels));
    }
    Ok(tauri::ipc::Response::new(packet))
}

/// V4-12/10–11：按预览标签取回导出目标诊断（统计、目标统计/取样与 nibble 警示位图）。
#[tauri::command]
pub fn prod_export_diagnostics(
    state: State<'_, ProdState>,
    tag: String,
) -> Result<tauri::ipc::Response, String> {
    let entry = state
        .diagnostics
        .get(&tag)
        .ok_or_else(|| "diagnostics.unavailable".to_string())?;
    let packet = super::diagnostics::encode_packet(&entry)?;
    Ok(tauri::ipc::Response::new(packet))
}

/// V4-02：本机上次确认的日常导出目录；未设置返回 null，离线时 available=false。
/// V4-11：附带目录身份与是否仍与同路径目录一致（仅有路径的旧偏好 identity 为 null）。
#[tauri::command]
pub fn prod_export_directory_default(
    state: State<'_, ProdState>,
) -> Result<serde_json::Value, String> {
    Ok(state
        .service
        .default_export_directory()
        .map_or(serde_json::Value::Null, |default| {
            json!({
                "path": default.path,
                "available": default.available,
                "identity": default.identity,
                "identityMatches": default.identity_matches,
            })
        }))
}

/// V4-11：用户确认使用某个位置（含仅有路径的旧偏好），核验并绑定当前目录身份。
#[tauri::command]
pub fn prod_export_directory_confirm(
    state: State<'_, ProdState>,
    path: String,
) -> Result<serde_json::Value, String> {
    let default = state
        .service
        .confirm_export_directory(std::path::Path::new(&path))
        .map_err(|error| state.fail(error))?;
    Ok(json!({
        "path": default.path,
        "available": default.available,
        "identity": default.identity,
        "identityMatches": default.identity_matches,
    }))
}

/// C11：确认范围后接纳一批导出。前端只给 ID、格式、尺寸与目标目录，不接受源路径。
#[tauri::command]
pub fn prod_export_begin(
    app: AppHandle,
    state: State<'_, ProdState>,
    req: lumicraft_service::batch_export::BatchExportRequest,
    preflight_id: Option<u64>,
    excluded_rows: Option<Vec<String>>,
) -> Result<serde_json::Value, String> {
    use lumicraft_service::batch_export::BatchStart;
    let excluded = excluded_rows.unwrap_or_default();
    let (started, newly_accepted) = match preflight_id {
        Some(id) => state
            .service
            .accept_output_review_tracked(&req, id, &excluded)
            .map_err(|error| state.fail(error))?,
        None => (
            state
                .service
                .export_begin(&req)
                .map_err(|error| state.fail(error))?,
            true,
        ),
    };
    let batch = match started {
        BatchStart::Accepted(batch) => batch,
        BatchStart::Busy => return Err(state.fail(ServiceError::Busy("batch"))),
    };
    let id = batch.id;
    // V4-11：同一确认标识的重复提交读取已接纳记录，不再启动第二个工作线程。
    if !newly_accepted {
        return Ok(batch.wire());
    }
    super::fix07_probe::record_ticket(&format!("accepted-{id}"), || {
        state.service.export_identity_for_evidence(id)
    });
    let wire = batch.wire();
    let service = Arc::clone(&state.service);
    let log_dir = state.log_dir.clone();
    let clock_origin = Arc::clone(&state.clock_origin);
    let trace = c12_trace_enabled();
    let accepted_us = state.process_us();
    let _ = app.emit(
        "prod-export-batch",
        json!({ "batchId": id, "status": "accepted", "batch": wire }),
    );
    std::thread::Builder::new()
        .name(format!("prod-export-{id}"))
        .spawn(move || {
            let started = Instant::now();
            let result = service.export_drive(id);
            let ms = started.elapsed().as_millis() as u64;
            let (status, detail) = match &result {
                Ok(batch) => (
                    "done",
                    serde_json::to_string(&batch.wire()).unwrap_or_default(),
                ),
                Err(error) => ("failed", error.stable_code()),
            };
            let _ = append_line(
                &log_dir,
                "production.jsonl",
                &json!({
                    "event": "export_batch", "batchId": id, "status": status,
                    "detail": detail, "ms": ms,
                    "memoryScope": lumicraft_service::MEMORY_BOUNDARY,
                })
                .to_string(),
            );
            if trace {
                use lumicraft_service::batch_export::BatchItemState;
                let (published, failed, not_run) = result.as_ref().map_or((0, 0, 0), |batch| {
                    let mut counts = (0, 0, 0);
                    for item in &batch.items {
                        match item.state {
                            BatchItemState::Published { .. } => counts.0 += 1,
                            BatchItemState::Failed { .. } => counts.1 += 1,
                            BatchItemState::NotRun
                            | BatchItemState::Cancelled { .. }
                            | BatchItemState::Skipped { .. }
                            | BatchItemState::ReceiptPending { .. } => counts.2 += 1,
                            BatchItemState::Pending | BatchItemState::Running => {}
                        }
                    }
                    counts
                });
                let _ = append_line(
                    &log_dir,
                    "c12-export.jsonl",
                    &json!({
                        "event": "batch",
                        "clock": "rust_instant_since_state_init_us",
                        "batchId": id,
                        "acceptedUs": accepted_us,
                        "terminalUs": elapsed_us(&clock_origin),
                        "status": status,
                        "published": published,
                        "failed": failed,
                        "notRun": not_run,
                    })
                    .to_string(),
                );
            }
            let _ = app.emit(
                "prod-export-batch",
                json!({ "batchId": id, "status": status, "detail": detail, "ms": ms }),
            );
        })
        .map_err(|_| {
            state.service.release_unstarted_export(id);
            state.fail(ServiceError::Busy("batch.thread"))
        })?;
    Ok(wire)
}

/// C11：查询当前或最近一批；切图／换组不影响。
#[tauri::command]
pub fn prod_export_status(
    state: State<'_, ProdState>,
    batch_id: Option<u64>,
) -> Result<serde_json::Value, String> {
    let batch = match batch_id {
        Some(id) => state.service.export_status(id),
        None => state.service.export_last(),
    };
    Ok(batch.map_or(serde_json::Value::Null, |b| b.wire()))
}

/// V4-11：按批次或队列身份读取统一任务视图（有序行、汇总、逐行可继续性与发布位置）。
#[tauri::command]
pub fn prod_export_task(
    state: State<'_, ProdState>,
    batch_id: Option<u64>,
    queue_id: Option<String>,
) -> Result<serde_json::Value, String> {
    let view = state
        .service
        .export_task_view(batch_id, queue_id.as_deref());
    serde_json::to_value(view).map_err(|_| state.fail(ServiceError::Fault("export.task.wire")))
}

/// V4-11：由服务核实已发布行的实际位置后打开所在目录或定位文件。
#[tauri::command]
pub fn prod_export_reveal_row(
    state: State<'_, ProdState>,
    batch_id: Option<u64>,
    queue_id: Option<String>,
    row_key: String,
    locate: bool,
) -> Result<serde_json::Value, String> {
    let path = state
        .service
        .export_row_location(batch_id, queue_id.as_deref(), &row_key)
        .map_err(|error| state.fail(error))?;
    reveal_path(&path, locate).map_err(|error| state.fail(error))?;
    Ok(json!({ "path": path.to_string_lossy() }))
}

/// 系统打开文件所在目录（`locate=false`）或定位文件（`locate=true`）。
pub(super) fn reveal_path(path: &Path, locate: bool) -> Result<(), ServiceError> {
    #[cfg(target_os = "macos")]
    {
        let mut command = std::process::Command::new("open");
        if locate {
            command.arg("-R");
        }
        command.arg(path);
        let status = command
            .status()
            .map_err(|_| ServiceError::Fault("export.reveal.failed"))?;
        if status.success() {
            Ok(())
        } else {
            Err(ServiceError::Fault("export.reveal.failed"))
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (path, locate);
        Err(ServiceError::Fault("export.reveal.unsupported"))
    }
}

/// V4-11：换目录重试前核对目标目录、计划文件名与同名冲突。
#[tauri::command]
pub fn prod_export_retry_target_check(
    state: State<'_, ProdState>,
    batch_id: u64,
    photo_id: String,
    target_dir: PathBuf,
) -> Result<serde_json::Value, String> {
    state
        .service
        .export_retry_target_check(batch_id, &photo_id, &target_dir)
        .map_err(|error| state.fail(error))
}

/// V4-11：按预检确认标识查询接纳状态（正在接纳/确定未接纳/已持久接纳与队列身份）。
#[tauri::command]
pub fn prod_export_accept_state(
    state: State<'_, ProdState>,
    preflight_id: u64,
) -> Result<serde_json::Value, String> {
    Ok(state.service.export_accept_state(preflight_id).map_or_else(
        || json!({ "state": "unknown" }),
        |view| serde_json::to_value(view).unwrap_or_else(|_| json!({ "state": "unknown" })),
    ))
}

#[tauri::command]
pub fn prod_export_stop(state: State<'_, ProdState>, batch_id: u64) -> bool {
    state.service.export_stop(batch_id)
}

#[tauri::command]
pub fn prod_export_retry(
    state: State<'_, ProdState>,
    batch_id: u64,
    photo_id: String,
    target_dir: Option<PathBuf>,
    expected_attempt: Option<u64>,
) -> Result<serde_json::Value, String> {
    state
        .service
        .export_retry_with_worker(batch_id, &photo_id, target_dir.as_ref(), expected_attempt)
        .map_err(|e| state.fail(e))?;
    Ok(state
        .service
        .export_status(batch_id)
        .map_or(serde_json::Value::Null, |b| b.wire()))
}

/// V3-10：手动继续一条未完成队列，只重派未完成项；返回新批次 ID 供任务面板跟踪。
#[tauri::command]
pub fn prod_export_continue(
    app: AppHandle,
    state: State<'_, ProdState>,
    batch_id: String,
) -> Result<serde_json::Value, String> {
    let id = state
        .service
        .export_continue(&batch_id)
        .map_err(|e| state.fail(e))?;
    let service = Arc::clone(&state.service);
    let log_dir = state.log_dir.clone();
    std::thread::Builder::new()
        .name(format!("prod-export-continue-{id}"))
        .spawn(move || {
            let result = service.export_drive(id);
            let status = if result.is_ok() { "done" } else { "failed" };
            let _ = append_line(
                &log_dir,
                "production.jsonl",
                &json!({
                    "event": "export_continue", "batchId": id, "from": batch_id,
                    "status": status,
                })
                .to_string(),
            );
            let _ = app.emit(
                "prod-export-batch",
                json!({ "batchId": id, "status": status }),
            );
        })
        .map_err(|_| {
            state.service.release_unstarted_export(id);
            state.fail(ServiceError::Busy("batch.thread"))
        })?;
    Ok(json!({ "batchId": id }))
}

/// V3-10：重开后列出未完成的导出队列，每项带冻结身份与可续跑状态（只读）。
#[tauri::command]
pub fn prod_export_unfinished(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    let queues = state
        .service
        .export_unfinished()
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({ "queues": queues }))
}

/// C32 D4：列出并只读核对未闭环的发布尝试。首次进入出片结果区即调用，不依赖旧批次；
/// 记录不可用时明确返回 `available=false`，不伪装成空结果。
#[tauri::command]
pub fn prod_publish_reconcile(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    match state.service.publish_reconcile_report() {
        Ok(report) => Ok(serde_json::json!({
            "available": true,
            "items": report.views,
            "damaged": report.damaged,
            "readError": report.read_error,
        })),
        Err(e) => Err(state.fail(e)),
    }
}

/// V3-03/4.1：导出目标预览。按当前确认文档与成片目标（原尺寸或长边 2048）离屏渲染，
/// 固定 sRGB SDR 末端，编码为 PNG 字节交前端显示，不写任何临时成片文件。
///
/// 有未确认草稿时服务返回 `export_preview_unconfirmed`，调用方应先确认再预览。
#[tauri::command]
pub async fn prod_export_preview(
    state: State<'_, ProdState>,
    original_size: bool,
    max_long_edge: Option<u32>,
    encode: Option<lumicraft_io::EncodeSpec>,
) -> Result<tauri::ipc::Response, String> {
    use lumicraft_service::batch_export::OutputSize;
    let size = max_long_edge.map_or(
        if original_size {
            OutputSize::Original
        } else {
            OutputSize::Fit2048
        },
        OutputSize::MaxLongEdge,
    );
    let service = state.service.clone();
    tauri::async_runtime::spawn_blocking(move || {
        // V3-18：按目标色与背景量化预览像素；编码仍是 PNG（浏览器无法直接显示成片容器）。
        let pixels = match encode.as_ref() {
            Some(spec) => service.export_preview_with_spec(size, spec)?,
            None => service.export_preview_for_size(size)?,
        };
        Ok(tauri::ipc::Response::new(lumicraft_io::encode_png(
            &pixels,
        )?))
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(|error| state.fail(error))
}
