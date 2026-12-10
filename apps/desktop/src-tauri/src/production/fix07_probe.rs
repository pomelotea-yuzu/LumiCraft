//! FIX07 D4 · 默认关闭的本机帧取证接缝。
//! 只在 `LUMICRAFT_FIX07_FRAME_PROBE=1` 时开放；字节只写到隔离的
//! `LUMICRAFT_FIX07_PROBE_DIR`，不进产品日志、诊断账本或 IPC 控制消息。

use serde_json::{Value, json};
use std::fs;
use std::path::PathBuf;

const MAX_ROI_SIDE: u32 = 128;

fn probe_dir() -> Option<PathBuf> {
    if std::env::var("LUMICRAFT_FIX07_FRAME_PROBE").as_deref() != Ok("1") {
        return None;
    }
    let dir = std::env::var("LUMICRAFT_FIX07_PROBE_DIR").ok()?;
    if dir.is_empty() {
        return None;
    }
    Some(PathBuf::from(dir))
}

pub(super) fn record_ticket(name: &str, evidence: impl FnOnce() -> Option<Value>) {
    if let Some(dir) = probe_dir()
        && let Some(value) = evidence()
        && fs::create_dir_all(&dir).is_ok()
    {
        let _ = fs::write(dir.join(format!("{name}.json")), value.to_string());
    }
}

/// 前端启动时只读一次；关闭时返回稳定的 `enabled=false`。
#[tauri::command]
pub fn prod_fix07_probe_config() -> Value {
    match probe_dir() {
        None => json!({"enabled": false}),
        Some(_) => {
            let roi = std::env::var("LUMICRAFT_FIX07_ROI").unwrap_or_default();
            json!({"enabled": true, "roi": roi})
        }
    }
}

/// 记录一次**已经实际 putImageData 完成**的有界照片帧 ROI。
/// 调用方必须在预览冻结处记下身份，并只在成功绘制后调用这里。
#[tauri::command]
pub fn prod_fix07_capture_frame(req: Value) -> Result<(), String> {
    let dir = probe_dir().ok_or("probe_disabled")?;
    let seq = req
        .get("frameSeq")
        .and_then(Value::as_u64)
        .ok_or("missing_frame_seq")?;
    let roi = req.get("roi").ok_or("missing_roi")?;
    let _x = roi
        .get("x")
        .and_then(Value::as_u64)
        .ok_or("missing_roi_x")? as u32;
    let _y = roi
        .get("y")
        .and_then(Value::as_u64)
        .ok_or("missing_roi_y")? as u32;
    let width = roi
        .get("width")
        .and_then(Value::as_u64)
        .ok_or("missing_roi_w")? as u32;
    let height = roi
        .get("height")
        .and_then(Value::as_u64)
        .ok_or("missing_roi_h")? as u32;
    if width == 0 || height == 0 || width > MAX_ROI_SIDE || height > MAX_ROI_SIDE {
        return Err("roi_out_of_bounds".to_string());
    }
    let bytes = req
        .get("rgba")
        .and_then(Value::as_array)
        .ok_or("missing_rgba")?;
    if bytes.len() != (width as usize) * (height as usize) * 4 {
        return Err("rgba_length_mismatch".to_string());
    }
    let mut rgba = Vec::with_capacity(bytes.len());
    for byte in bytes {
        rgba.push(byte.as_u64().ok_or("rgba_not_u8")? as u8);
    }
    fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let stem = format!("frame-{seq}");
    let mut meta = req.clone();
    meta.as_object_mut()
        .ok_or("invalid_request")?
        .remove("rgba");
    let ticket = fs::read_to_string(dir.join(format!("ticket-{seq}.json")))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok());
    if let Some(ticket) = ticket {
        for key in [
            "imagingId",
            "variantId",
            "revisionToken",
            "revision",
            "nonDraft",
        ] {
            meta[key] = ticket[key].clone();
        }
        meta["ticket"] = ticket;
    }
    fs::write(dir.join(format!("{stem}.json")), meta.to_string())
        .map_err(|error| error.to_string())?;
    fs::write(dir.join(format!("{stem}.rgba")), rgba).map_err(|error| error.to_string())?;
    Ok(())
}
