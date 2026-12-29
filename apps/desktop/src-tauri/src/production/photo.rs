//! V4-5.5/1.4 · 原生照片层命令与暂存帧（位于 WebView 下方呈现、按需取色）。
//!
//! 默认启用；`LUMICRAFT_PHOTO_LAYER=0` 可退回网页画布路径（诊断/兼容）。
//! 预览成帧时把已接纳帧的 GPU 显示纹理或 RGBA8 暂存一份，前端接纳并请求呈现后
//! 由原生层直接呈现；取色按帧身份从当前呈现纹理读小区域。

use super::*;
use lumicraft_service::photo_layer::{PhotoLayer, SampleError};
use lumicraft_service::preview_metal::NativeTexture;
use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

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

const STAGE_SLOTS: usize = 8;

#[derive(Debug, Default)]
pub(crate) struct PhotoStage {
    /// 有界已接纳帧队列：前端呈现回执可能晚于后续结果到达，保留最近几帧按 key 取用；
    /// 每帧的 GPU 显示纹理自带资源租约，队列上限固定。
    frames: Mutex<VecDeque<StagedPhoto>>,
    /// 原生层已成功呈现过至少一帧（之后预览改走 GPU 直出元数据帧）。
    native_ready: AtomicBool,
    /// 连续呈现失败计数：瞬时 drawable/队列压力不立刻关闭直出，连续失败才回退。
    native_failures: AtomicU32,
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

    /// 记录一次原生呈现结果：成功保持直出；连续失败达到阈值才退回像素路径。
    pub fn note_native_present(&self, ok: bool) {
        if ok {
            self.native_failures.store(0, Ordering::Release);
            self.native_ready.store(true, Ordering::Release);
            return;
        }
        if self.native_ready.load(Ordering::Acquire) {
            let failures = self.native_failures.fetch_add(1, Ordering::AcqRel) + 1;
            if failures >= 30 {
                self.native_failures.store(0, Ordering::Release);
                self.native_ready.store(false, Ordering::Release);
            }
        }
    }

    fn key_of(frame: &StagedPhoto) -> &str {
        match frame {
            StagedPhoto::Bytes(frame) => &frame.key,
            StagedPhoto::Native(frame) => &frame.key,
        }
    }

    fn push(&self, frame: StagedPhoto) {
        if let Ok(mut frames) = self.frames.lock() {
            let key = Self::key_of(&frame).to_string();
            frames.retain(|old| Self::key_of(old) != key);
            frames.push_back(frame);
            while frames.len() > STAGE_SLOTS {
                frames.pop_front();
            }
        }
    }

    /// 暂存已接纳 CPU RGBA8 帧（有界队列；替换同 key）。
    pub fn stage(&self, key: String, width: u32, height: u32, color_space: String, rgba: Vec<u8>) {
        self.push(StagedPhoto::Bytes(StagedFrame {
            key,
            width,
            height,
            color_space,
            rgba,
        }));
    }

    /// 暂存已接纳 GPU 显示纹理帧（原生直出；有界队列）。
    pub fn stage_native(&self, key: String, texture: NativeTexture) {
        self.push(StagedPhoto::Native(StagedNative { key, texture }));
    }

    fn take(&self, key: &str) -> Option<StagedPhoto> {
        let mut frames = self.frames.lock().ok()?;
        let index = frames.iter().position(|frame| Self::key_of(frame) == key)?;
        frames.remove(index)
    }

    pub fn clear(&self) {
        if let Ok(mut frames) = self.frames.lock() {
            frames.clear();
        }
        self.native_ready.store(false, Ordering::Release);
        self.native_failures.store(0, Ordering::Release);
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhotoPresentReq {
    pub key: String,
    pub rect: WireRect,
    #[serde(default)]
    pub background: Option<String>,
    /// V4-12/9：原生层所有权与显示代次栅栏。
    pub owner: String,
    pub display_generation: u64,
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

/// V4-12/9：新照片/新上下文接管原生照片层；先撤下旧层并作废旧帧。
#[tauri::command]
pub fn prod_photo_claim(
    window: tauri::WebviewWindow,
    state: State<'_, ProdState>,
    owner: String,
    display_generation: u64,
    background: Option<String>,
) -> bool {
    let claimed = state
        .photo_lease
        .lock()
        .map(|mut lease| lease.claim(&owner, display_generation))
        .unwrap_or(false);
    if std::env::var_os("LUMICRAFT_PHOTO_DEBUG").is_some() {
        eprintln!("photo_claim owner={owner} gen={display_generation} claimed={claimed}");
    }
    if !claimed {
        return false;
    }
    state.photo_stage.clear();
    if let Some(color) = background.as_deref().and_then(parse_hex_color)
        && let Ok(host) = window.ns_view()
    {
        PhotoLayer::set_window_background(host, color.0, color.1, color.2);
    }
    if let Ok(slot) = state.photo_layer.lock()
        && let Some(layer) = slot.as_ref()
    {
        layer.set_hidden(true);
    }
    true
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
    let allowed = state
        .photo_lease
        .lock()
        .map(|mut lease| lease.allows_present(&req.owner, req.display_generation))
        .unwrap_or(false);
    if !allowed {
        // 旧照片/旧面板或旧显示代次的晚到呈现不得覆盖当前原生层。
        return Ok(false);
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
    stage.note_native_present(ok);
    if std::env::var_os("LUMICRAFT_PHOTO_DEBUG").is_some() {
        eprintln!(
            "photo_present key={} ok={} ready={}",
            req.key,
            ok,
            stage.native_ready()
        );
    }
    Ok(ok)
}

/// 隐藏原生照片层（切到无照片界面/离开修图时调用）。
#[tauri::command]
pub fn prod_photo_hide(
    state: State<'_, ProdState>,
    owner: String,
    display_generation: u64,
) -> bool {
    let allowed = state
        .photo_lease
        .lock()
        .map(|lease| lease.allows_hide(&owner, display_generation))
        .unwrap_or(false);
    if std::env::var_os("LUMICRAFT_PHOTO_DEBUG").is_some() {
        eprintln!("photo_hide owner={owner} gen={display_generation} allowed={allowed}");
    }
    if !allowed {
        // 旧照片/旧面板的晚到隐藏不得撤下新层，也不得清掉新层待呈现帧。
        return false;
    }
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

#[cfg(test)]
mod stage_tests {
    use super::*;

    #[test]
    fn stage_keeps_bounded_recent_frames_for_late_present() {
        let stage = PhotoStage::new();
        for seq in 1..=(STAGE_SLOTS as u64 + 2) {
            stage.stage(
                format!("preview:{seq}"),
                seq as u32,
                4,
                "srgb".to_string(),
                vec![0; 16],
            );
        }
        assert!(stage.take("preview:1").is_none(), "超出上限的旧帧被淘汰");
        assert!(stage.take("preview:2").is_none(), "超出上限的旧帧被淘汰");
        assert!(stage.take("preview:3").is_some(), "最近帧仍可按 key 取用");
        assert!(stage.take("preview:6").is_some());
        assert!(stage.take("preview:6").is_none(), "同 key 只消费一次");
        stage.clear();
        assert!(stage.take("preview:4").is_none());
    }
}
