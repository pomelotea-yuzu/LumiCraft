//! V4-5.5/1.4 · 原生照片层命令与暂存帧（位于 WebView 下方呈现、按需取色）。
//!
//! 默认启用；`LUMICRAFT_PHOTO_LAYER=0` 可退回网页画布路径（诊断/兼容）。
//! 预览成帧时把已接纳帧的 GPU 显示纹理或 RGBA8 暂存一份，前端接纳并请求呈现后
//! 由原生层直接呈现；取色按帧身份从当前呈现纹理读小区域。

use super::*;
use lumicraft_service::photo_layer::{PhotoLayer, SampleError};
use lumicraft_service::preview_metal::NativeTexture;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

/// 是否启用原生照片层（默认启用；显式设 `0` 关闭）。
pub(crate) fn photo_layer_enabled() -> bool {
    std::env::var("LUMICRAFT_PHOTO_LAYER").as_deref() != Ok("0")
}

/// 是否启用按需取色探针（随原生照片层在正式页取样并写 fix02 `sample` 行）。
pub(crate) fn canvas_probe_enabled() -> bool {
    std::env::var("LUMICRAFT_CANVAS_PROBE").as_deref() == Ok("1")
}

/// 预览侧暂存的最新一帧（仅原生照片层模式）。
#[derive(Debug)]
pub(crate) struct StagedFrame {
    pub key: String,
    pub width: u32,
    pub height: u32,
    pub color_space: String,
    pub rgba: Vec<u8>,
}

/// 原生 GPU 显示纹理暂存（设备侧已完成 sRGB/P3 转换，不携带 CPU 字节）。
#[derive(Debug)]
pub(crate) struct StagedNative {
    pub key: String,
    pub texture: NativeTexture,
}

/// 暂存帧：CPU RGBA8（首帧/回退/非快路）或 GPU 显示纹理（直出）。
#[derive(Debug)]
pub(crate) enum StagedPhoto {
    Bytes(StagedFrame),
    Native(StagedNative),
}

#[derive(Debug, Default)]
pub(crate) struct PhotoStage {
    frame: Mutex<Option<StagedPhoto>>,
    /// 原生层已成功呈现过至少一帧（之后预览改走 GPU 直出元数据帧）。
    native_ready: AtomicBool,
}

impl PhotoStage {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// 原生层已就绪（至少成功呈现过一次）。
    #[must_use]
    pub fn native_ready(&self) -> bool {
        self.native_ready.load(Ordering::Acquire)
    }

    pub fn mark_native_ready(&self, ready: bool) {
        self.native_ready.store(ready, Ordering::Release);
    }

    /// 暂存最新已接纳帧（CPU RGBA8；替换旧帧；有界一份）。
    pub fn stage(&self, key: String, width: u32, height: u32, color_space: String, rgba: Vec<u8>) {
        if let Ok(mut slot) = self.frame.lock() {
            *slot = Some(StagedPhoto::Bytes(StagedFrame {
                key,
                width,
                height,
                color_space,
                rgba,
            }));
        }
    }

    /// 暂存最新 GPU 显示纹理帧（原生直出）。
    pub fn stage_native(&self, key: String, texture: NativeTexture) {
        if let Ok(mut slot) = self.frame.lock() {
            *slot = Some(StagedPhoto::Native(StagedNative { key, texture }));
        }
    }

    fn take(&self, key: &str) -> Option<StagedPhoto> {
        let mut slot = self.frame.lock().ok()?;
        let matches = match slot.as_ref() {
            Some(StagedPhoto::Bytes(frame)) => frame.key == key,
            Some(StagedPhoto::Native(frame)) => frame.key == key,
            None => false,
        };
        if matches { slot.take() } else { None }
    }

    pub fn clear(&self) {
        if let Ok(mut slot) = self.frame.lock() {
            *slot = None;
        }
        self.native_ready.store(false, Ordering::Release);
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhotoPresentReq {
    pub key: String,
    pub rect: WireRect,
    #[serde(default)]
    pub background: Option<String>,
}

#[derive(Debug, Clone, Copy, Deserialize)]
pub struct WireRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

fn parse_hex_color(text: &str) -> Option<(f32, f32, f32)> {
    let hex = text.trim().trim_start_matches('#');
    if hex.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some((
        f32::from(r) / 255.0,
        f32::from(g) / 255.0,
        f32::from(b) / 255.0,
    ))
}

/// 呈现一帧到原生照片层（窗口 WebView 下方）：懒创建视图并让 WebView/页面照片区透明。
#[tauri::command]
pub fn prod_photo_present(
    window: tauri::WebviewWindow,
    state: State<'_, ProdState>,
    req: PhotoPresentReq,
) -> Result<bool, String> {
    if !req.rect.x.is_finite()
        || !req.rect.y.is_finite()
        || !req.rect.width.is_finite()
        || !req.rect.height.is_finite()
        || req.rect.width <= 0.0
        || req.rect.height <= 0.0
    {
        return Err("photo.present_rect".to_string());
    }
    let host = window.ns_view().map_err(|error| error.to_string())?;
    let stage = Arc::clone(&state.photo_stage);
    let Some(staged) = stage.take(&req.key) else {
        return Ok(false);
    };
    let mut slot = state
        .photo_layer
        .lock()
        .map_err(|_| "photo.lock".to_string())?;
    if slot.is_none() {
        let scale = window.scale_factor().unwrap_or(2.0);
        let _ = PhotoLayer::make_webview_transparent(host);
        let layer = PhotoLayer::create(scale as f32).ok_or("photo.view_unavailable")?;
        layer.attach_below(host);
        *slot = Some(layer);
    }
    if let Some(color) = req.background.as_deref().and_then(parse_hex_color) {
        PhotoLayer::set_window_background(host, color.0, color.1, color.2);
    }
    let Some(layer) = slot.as_ref() else {
        return Ok(false);
    };
    layer.place(req.rect.x, req.rect.y, req.rect.width, req.rect.height);
    let ok = match staged {
        StagedPhoto::Bytes(frame) => layer
            .present(
                &frame.key,
                &frame.rgba,
                frame.width,
                frame.height,
                &frame.color_space,
            )
            .is_ok(),
        StagedPhoto::Native(frame) => layer.present_gpu(&frame.key, &frame.texture).is_ok(),
    };
    stage.mark_native_ready(ok);
    Ok(ok)
}

/// 隐藏原生照片层（切到无照片界面/离开修图时调用）。
#[tauri::command]
pub fn prod_photo_hide(state: State<'_, ProdState>) -> bool {
    state.photo_stage.clear();
    if let Ok(slot) = state.photo_layer.lock()
        && let Some(layer) = slot.as_ref()
    {
        layer.set_hidden(true);
        return true;
    }
    false
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhotoSampleReq {
    pub key: String,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// 按需取色：从当前呈现纹理读取有界小区域，返回帧身份与色域；帧已过期返回 `stale=true`。
#[tauri::command]
pub fn prod_photo_sample(
    state: State<'_, ProdState>,
    req: PhotoSampleReq,
) -> Result<serde_json::Value, String> {
    if req.width == 0 || req.height == 0 || u64::from(req.width) * u64::from(req.height) > 4096 {
        return Err("photo_sample.bounds".to_string());
    }
    let slot = state
        .photo_layer
        .lock()
        .map_err(|_| "photo.lock".to_string())?;
    let Some(layer) = slot.as_ref() else {
        return Err("photo_sample.unavailable".to_string());
    };
    let presented = layer.current_key();
    match layer.sample(&req.key, req.x, req.y, req.width, req.height) {
        Ok(sample) => Ok(json!({
            "frameKey": req.key,
            "presentedKey": presented,
            "stale": false,
            "width": sample.width,
            "height": sample.height,
            "colorSpace": sample.color_space_name(),
            "rgba": sample.rgba,
        })),
        Err(SampleError::Stale) => Ok(json!({
            "frameKey": req.key,
            "presentedKey": presented,
            "stale": true,
        })),
        Err(SampleError::Range) => Err("photo_sample.range".to_string()),
        Err(SampleError::BadArgument) => Err("photo_sample.bad_arg".to_string()),
        Err(SampleError::Unavailable) => Err("photo_sample.unavailable".to_string()),
    }
}
