//! C03 桌面验证入口（任务 6.1–6.3）。
//!
//! 这一层只做壳：原生文件选择由前端调用 dialog 插件；Rust 侧把路径交给生产服务，
//! 把帧封成带接纳标识的二进制消息，把单张导出放到后台线程，并把阶段观测写成脱敏日志。
//! **不读 C02 夹具，不调用原型 `Photo` 缓存，不在 JS 重算像素。**

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use lumicraft_core::{ParamValue, PixelRegion, RenderTarget, SourceKind};
use lumicraft_service::{
    CancelOutcome, EditorService, ExportSpec, ExportStart, FrameMeta, OutputFormat,
    PreviewDecision, PreviewEvent, ServiceError, TraceContext, ViewportSignature,
};
use serde::Deserialize;
use serde_json::json;
use tauri::ipc::Response;
use tauri::{AppHandle, Emitter, State};

use crate::{append_line, sanitize_name};

#[derive(Debug)]
pub struct ProdState {
    pub service: Arc<EditorService>,
    pub log_dir: PathBuf,
    pub export_dir: PathBuf,
    last_error: Mutex<Option<String>>,
}

impl ProdState {
    #[must_use]
    pub fn new(log_dir: PathBuf, export_dir: PathBuf) -> Self {
        Self {
            service: Arc::new(EditorService::new()),
            log_dir,
            export_dir,
            last_error: Mutex::new(None),
        }
    }

    fn fail(&self, error: ServiceError) -> String {
        let code = error.stable_code();
        if let Ok(mut last) = self.last_error.lock() {
            *last = Some(code.clone());
        }
        code
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParamReq {
    pub exposure: f32,
    pub temperature: f32,
    pub tint: f32,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WireViewport {
    pub width: u32,
    pub height: u32,
    pub dpr_milli: u32,
    pub pan_x: i32,
    pub pan_y: i32,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewReq {
    pub seq: u64,
    pub view_generation: u64,
    pub viewport: WireViewport,
    /// "fit" | "full100"
    pub mode: String,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportReq {
    pub output_name: String,
    /// "png" | "jpeg"
    pub format: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrontendTraceReq {
    /// 只允许 ipc / draw 两个跨进程阶段。
    pub event: String,
    pub source_id: String,
    pub seq: u64,
    pub micros: u64,
    pub detail: String,
}

/// 6.1：打开用户选定的文件。失败只回稳定码，下一次打开仍可成功。
#[tauri::command]
pub fn prod_open(state: State<'_, ProdState>, path: String) -> Result<serde_json::Value, String> {
    let info = state
        .service
        .open(Path::new(&path))
        .map_err(|e| state.fail(e))?;
    Ok(json!({
        "sourceId": info.source_id,
        "identity": info.identity,
        "sourceKind": if info.source_kind == SourceKind::Raw { "raw" } else { "ordinary" },
        "width": info.effective_size.0,
        "height": info.effective_size.1,
    }))
}

/// 6.1：写草稿参数。三个 key 都是 C03 冻结的稳定标识。
#[tauri::command]
pub fn prod_set_params(
    state: State<'_, ProdState>,
    req: ParamReq,
) -> Result<serde_json::Value, String> {
    for (key, value) in [
        ("exposure.ev", req.exposure),
        ("color.temperature", req.temperature),
        ("color.tint", req.tint),
    ] {
        if !value.is_finite() {
            return Err(state.fail(ServiceError::Fault("non_finite_param")));
        }
        state
            .service
            .set_param(key, ParamValue::F32(value))
            .map_err(|e| state.fail(e))?;
    }
    Ok(json!({ "draft": "set" }))
}

/// 6.1：确认快照。导出只接受这里交出去的已提交值。
#[tauri::command]
pub fn prod_commit(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    let snapshot = state.service.commit().map_err(|e| state.fail(e))?;
    Ok(json!({
        "imagingId": snapshot.imaging_id(),
        "revision": snapshot.revision,
        "planId": lumicraft_core::RenderPlan::compile(&snapshot, RenderTarget::Full)
            .map(|p| p.plan_id)
            .unwrap_or_default(),
    }))
}

/// 6.2：返回 4 字节小端元数长度 + JSON + RGBA8；控制消息永不带像素。
#[tauri::command]
pub fn prod_preview(state: State<'_, ProdState>, req: PreviewReq) -> Result<Response, String> {
    if req.width == 0 || req.height == 0 || req.width > 16_384 || req.height > 16_384 {
        return Err(state.fail(ServiceError::Fault("invalid_viewport")));
    }
    // 视图代次由前端唯一驱动：每次请求前把前端代次写进服务，避免两份计数失步后
    // 每一帧都因 accepted=false 被丢弃、画布永远停在旧图（切视图后换图不刷新）。
    state.service.set_view_generation(req.view_generation);
    let viewport = ViewportSignature {
        width: req.viewport.width,
        height: req.viewport.height,
        dpr_milli: req.viewport.dpr_milli,
        pan_x: req.viewport.pan_x,
        pan_y: req.viewport.pan_y,
    };
    let target = match req.mode.as_str() {
        "fit" => RenderTarget::Fit {
            width: req.width,
            height: req.height,
        },
        "full100" => RenderTarget::Region(PixelRegion {
            x: req.x,
            y: req.y,
            width: req.width,
            height: req.height,
        }),
        _ => return Err(state.fail(ServiceError::Fault("unknown_view_mode"))),
    };
    let task = match state
        .service
        .request_preview(req.seq, viewport, target)
        .map_err(|e| state.fail(e))?
    {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    let started = Instant::now();
    let outcome = state.service.execute_preview(&task);
    // 无论成功失败都要把票交还状态机，否则一次失败会让后续请求永远排在待处理槽里。
    let completion = match &outcome {
        Ok(frame) => state
            .service
            .complete_preview(task.token, Ok(frame.clone())),
        Err(error) => state
            .service
            .complete_preview(task.token, Err(error.clone())),
    };
    let result = outcome.map_err(|e| state.fail(e))?;
    let pixels = result.pixels;
    let mut accepted = completion
        .events
        .iter()
        .any(|e| matches!(e, PreviewEvent::FrameAccepted(_)));
    accepted &= task.identity.view_generation == req.view_generation;
    let source_id = state
        .service
        .open_info()
        .map(|i| i.source_id)
        .unwrap_or_default();
    let meta = FrameMeta {
        version: lumicraft_service::FRAME_VERSION,
        source_id,
        view_generation: task.identity.view_generation,
        viewport,
        edit_generation: task.identity.edit_generation,
        seq: req.seq,
        plan_id: task.plan_id,
        width: pixels.width,
        height: pixels.height,
        color_space: "srgb".to_string(),
        accepted,
        render_us: started.elapsed().as_micros() as u64,
    };
    let encoded =
        lumicraft_service::frame::encode(&meta, &pixels.rgba).map_err(|e| state.fail(e))?;
    Ok(Response::new(encoded))
}

/// 6.1：单张后台导出。成功发布前可由 6.2 的取消入口打断。
#[tauri::command]
pub fn prod_export(
    app: AppHandle,
    state: State<'_, ProdState>,
    req: ExportReq,
) -> Result<u64, String> {
    let snapshot = state
        .service
        .committed()
        .ok_or_else(|| state.fail(ServiceError::NotCommitted))?;
    let format = match req.format.as_str() {
        "png" => OutputFormat::Png,
        "jpeg" => OutputFormat::Jpeg,
        _ => return Err(state.fail(ServiceError::Fault("unsupported_format"))),
    };
    let target = state.export_dir.join(format!(
        "{}.{}",
        sanitize_name(&req.output_name),
        format.extension()
    ));
    let task = match state
        .service
        .submit_export(ExportSpec {
            snapshot,
            format,
            target,
        })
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

/// 6.3：缓存、预算与阶段汇总。字段都是计数／短标识，不含路径与原片信息。
#[tauri::command]
pub fn prod_diagnostics(state: State<'_, ProdState>) -> serde_json::Value {
    let cache = state.service.cache_stats();
    let budget = state.service.budget_snapshot();
    let summary = state.service.trace_summary();
    json!({
        "source": state.service.open_info().map(|i| i.source_id),
        "revision": state.service.committed().map(|s| s.revision),
        "imagingId": state.service.committed().map(|s| s.imaging_id()),
        "cache": {
            "hits": cache.hits, "misses": cache.misses,
            "evictions": cache.evictions, "inserts": cache.inserts,
            "skipped": cache.skipped, "bytes": cache.bytes,
        },
        "budget": {
            "source": budget.source, "work": budget.work,
            "previewFrame": budget.preview_frame, "ipcCopy": budget.ipc_copy,
            "encode": budget.encode, "exportSlot": budget.export_slot,
            "peakWork": budget.peak_work, "peakFrame": budget.peak_frame,
            "rejects": budget.rejects,
        },
        "stages": serde_json::to_value(summary).unwrap_or_default(),
        "memoryScope": lumicraft_service::MEMORY_BOUNDARY,
        "ipcClockScope": lumicraft_service::IPC_BOUNDARY,
        "lastError": state.last_error.lock().map_or(None, |e| e.clone()),
    })
}

/// 6.3：前端只回传 ipc/draw 两个时间点和脱敏细节，不回传像素或路径。
#[tauri::command]
pub fn prod_record_frontend(
    state: State<'_, ProdState>,
    req: FrontendTraceReq,
) -> Result<(), String> {
    if !matches!(req.event.as_str(), "ipc" | "draw") {
        return Err("event must be ipc or draw".to_string());
    }
    if req.source_id.len() > 64 || req.detail.len() > 128 || req.detail.contains('/') {
        return Err("unsanitized frontend trace".to_string());
    }
    state.service.trace().emit(
        if req.event == "ipc" { "ipc" } else { "draw" },
        TraceContext::source(req.source_id.clone()).with_seq(req.seq),
        req.micros,
        &req.detail,
    );
    append_line(
        &state.log_dir,
        "production.jsonl",
        &json!({
            "event": req.event, "source": req.source_id, "seq": req.seq,
            "micros": req.micros, "detail": req.detail,
        })
        .to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protocol_stage_names_are_fixed() {
        // 固定口径：6.3 报告按这些阶段汇总，改名等于换协议。
        assert_eq!(
            ServiceError::Busy("export").stable_code(),
            "service.busy.export"
        );
        let meta = FrameMeta {
            version: lumicraft_service::FRAME_VERSION,
            source_id: "sha256:abc#png".to_string(),
            view_generation: 1,
            viewport: ViewportSignature {
                width: 2,
                height: 2,
                dpr_milli: 2000,
                pan_x: 0,
                pan_y: 0,
            },
            edit_generation: 1,
            seq: 1,
            plan_id: "p".to_string(),
            width: 2,
            height: 2,
            color_space: "srgb".to_string(),
            accepted: true,
            render_us: 1,
        };
        let bytes = lumicraft_service::frame::encode(&meta, &[0; 16]).unwrap();
        let decoded = lumicraft_service::frame::decode(&bytes).unwrap();
        assert!(decoded.meta.accepted);
        assert_eq!(decoded.meta.color_space, "srgb");
    }
}
