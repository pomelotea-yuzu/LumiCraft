//! V4-5.5/1.4 · 原生照片层（位于 WKWebView 下方的 SDR 呈现）Rust 句柄。
//!
//! 桥接见 `photo_layer_bridge.m`：WebView 透明后，已接纳的 RGBA8 帧上传到本层
//! CAMetalLayer 纹理呈现；支持按需取色（帧身份 + 色域 + 坐标）与窗口底色设置。
//! 非 macOS 返回不可用，不伪造呈现能力。

#![allow(
    unsafe_code,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::doc_markdown,
    clippy::not_unsafe_ptr_arg_deref,
    clippy::semicolon_if_nothing_returned,
    clippy::match_same_arms,
    reason = "NSView/CAMetalLayer/Metal 呈现是 Apple 框架 FFI 接缝；坐标与尺寸由调用方校验"
)]

/// 按需取色结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColorSample {
    pub width: u32,
    pub height: u32,
    /// 0 = sRGB，1 = Display P3（与呈现纹理色域一致）。
    pub color_space: i32,
    pub rgba: Vec<u8>,
}

impl ColorSample {
    #[must_use]
    pub const fn color_space_name(&self) -> &'static str {
        if self.color_space == 1 {
            "display-p3"
        } else {
            "srgb"
        }
    }
}

/// 取色错误：帧身份过期 / 区域越界 / 平台不可用。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleError {
    Stale,
    Range,
    Unavailable,
    BadArgument,
}

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn lc_photo_view_create(scale: f64) -> *mut core::ffi::c_void;
    fn lc_photo_view_destroy(handle: *mut core::ffi::c_void);
    fn lc_photo_view_attach_below(
        handle: *mut core::ffi::c_void,
        host_view: *mut core::ffi::c_void,
    );
    fn lc_photo_make_webview_transparent(host_view: *mut core::ffi::c_void) -> i32;
    fn lc_photo_set_window_background(host_view: *mut core::ffi::c_void, r: f64, g: f64, b: f64);
    fn lc_photo_view_place(handle: *mut core::ffi::c_void, x: f64, y: f64, w: f64, h: f64);
    fn lc_photo_view_set_hidden(handle: *mut core::ffi::c_void, hidden: i32);
    fn lc_photo_view_present(
        handle: *mut core::ffi::c_void,
        key: *const core::ffi::c_char,
        rgba: *const u8,
        w: u32,
        h: u32,
        color_space_kind: i32,
    ) -> i32;
    fn lc_photo_view_present_gpu(
        handle: *mut core::ffi::c_void,
        key: *const core::ffi::c_char,
        preview_tex_handle: *mut core::ffi::c_void,
        w: u32,
        h: u32,
        color_space_kind: i32,
    ) -> i32;
    fn lc_photo_view_sample(
        handle: *mut core::ffi::c_void,
        key: *const core::ffi::c_char,
        x: u32,
        y: u32,
        w: u32,
        h: u32,
        out: *mut u8,
        out_w: *mut u32,
        out_h: *mut u32,
        out_space: *mut i32,
    ) -> i32;
    fn lc_photo_view_current_key(handle: *mut core::ffi::c_void) -> *const core::ffi::c_char;
}

/// 原生照片层句柄。Drop 释放 ObjC 对象。
pub struct PhotoLayer {
    #[cfg(target_os = "macos")]
    handle: *mut core::ffi::c_void,
    #[cfg(not(target_os = "macos"))]
    handle: core::marker::PhantomData<()>,
}

#[allow(unsafe_code, reason = "NSView 句柄仅在 Tauri 主线程命令里串行访问")]
unsafe impl Send for PhotoLayer {}

#[allow(unsafe_code, reason = "NSView 句柄仅在 Tauri 主线程命令里串行访问")]
unsafe impl Sync for PhotoLayer {}

impl core::fmt::Debug for PhotoLayer {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("PhotoLayer")
    }
}

impl PhotoLayer {
    /// 创建原生照片层视图；设备或管线失败返回 `None`。
    #[must_use]
    pub fn create(scale: f32) -> Option<Self> {
        #[cfg(target_os = "macos")]
        {
            let handle = unsafe { lc_photo_view_create(f64::from(scale)) };
            if handle.is_null() {
                None
            } else {
                Some(Self { handle })
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = scale;
            None
        }
    }

    /// 挂到宿主 WKWebView 下方。
    pub fn attach_below(&self, host_view: *mut core::ffi::c_void) {
        #[cfg(target_os = "macos")]
        unsafe {
            lc_photo_view_attach_below(self.handle, host_view)
        }
        #[cfg(not(target_os = "macos"))]
        let _ = host_view;
    }

    /// 让 WebView 透明；返回是否成功。
    pub fn make_webview_transparent(host_view: *mut core::ffi::c_void) -> bool {
        #[cfg(target_os = "macos")]
        {
            unsafe { lc_photo_make_webview_transparent(host_view) == 0 }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = host_view;
            false
        }
    }

    /// 设置窗口底色（网页透明处露出的颜色）。
    pub fn set_window_background(host_view: *mut core::ffi::c_void, r: f32, g: f32, b: f32) {
        #[cfg(target_os = "macos")]
        unsafe {
            lc_photo_set_window_background(host_view, f64::from(r), f64::from(g), f64::from(b));
        }
        #[cfg(not(target_os = "macos"))]
        let _ = (host_view, r, g, b);
    }

    /// 以宿主内容区左上原点的点坐标放置视图。
    pub fn place(&self, x: f32, y: f32, width: f32, height: f32) {
        #[cfg(target_os = "macos")]
        unsafe {
            lc_photo_view_place(
                self.handle,
                f64::from(x),
                f64::from(y),
                f64::from(width),
                f64::from(height),
            );
        }
        #[cfg(not(target_os = "macos"))]
        let _ = (x, y, width, height);
    }

    pub fn set_hidden(&self, hidden: bool) {
        #[cfg(target_os = "macos")]
        unsafe {
            lc_photo_view_set_hidden(self.handle, i32::from(hidden));
        }
        #[cfg(not(target_os = "macos"))]
        let _ = hidden;
    }

    /// 上传并呈现一帧 RGBA8（`color_space` 为 "srgb" | "display-p3"）。
    ///
    /// # Errors
    /// 参数/像素长度不符、设备或 drawable 失败时返回错误码。
    pub fn present(
        &self,
        key: &str,
        rgba: &[u8],
        width: u32,
        height: u32,
        color_space: &str,
    ) -> Result<(), i32> {
        #[cfg(target_os = "macos")]
        {
            let expected =
                usize::try_from(u64::from(width) * u64::from(height) * 4).map_err(|_| 4_i32)?;
            if width == 0 || height == 0 || rgba.len() < expected {
                return Err(4);
            }
            let key = std::ffi::CString::new(key).map_err(|_| 4_i32)?;
            let space = i32::from(color_space == "display-p3");
            let rc = unsafe {
                lc_photo_view_present(
                    self.handle,
                    key.as_ptr(),
                    rgba.as_ptr(),
                    width,
                    height,
                    space,
                )
            };
            if rc == 0 { Ok(()) } else { Err(rc) }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (key, rgba, width, height, color_space);
            Err(1)
        }
    }

    /// 直接呈现 GPU 显示纹理（RGBA8Unorm，设备侧已完成 sRGB/P3 转换），不经 CPU 上传。
    ///
    /// # Errors
    /// 参数不符、设备或 drawable 失败时返回错误码。
    pub fn present_gpu(
        &self,
        key: &str,
        texture: &crate::preview_metal::NativeTexture,
    ) -> Result<(), i32> {
        #[cfg(target_os = "macos")]
        {
            let key = std::ffi::CString::new(key).map_err(|_| 4_i32)?;
            let rc = unsafe {
                lc_photo_view_present_gpu(
                    self.handle,
                    key.as_ptr(),
                    texture.raw_handle(),
                    texture.width,
                    texture.height,
                    texture.color_space,
                )
            };
            if rc == 0 { Ok(()) } else { Err(rc) }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (key, texture);
            Err(1)
        }
    }

    /// 从当前呈现纹理按需取小区域（帧像素坐标）。
    ///
    /// # Errors
    /// 帧身份不是当前呈现帧（`Stale`）、区域越界或参数非法。
    pub fn sample(
        &self,
        key: &str,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
    ) -> Result<ColorSample, SampleError> {
        #[cfg(target_os = "macos")]
        {
            if width == 0
                || height == 0
                || u64::from(width) * u64::from(height) > 4096
                || x.checked_add(width).is_none()
                || y.checked_add(height).is_none()
            {
                return Err(SampleError::BadArgument);
            }
            let key = std::ffi::CString::new(key).map_err(|_| SampleError::BadArgument)?;
            let count = usize::try_from(u64::from(width) * u64::from(height) * 4)
                .map_err(|_| SampleError::BadArgument)?;
            let mut out = vec![0u8; count];
            let mut ow = 0u32;
            let mut oh = 0u32;
            let mut space = 0i32;
            let rc = unsafe {
                lc_photo_view_sample(
                    self.handle,
                    key.as_ptr(),
                    x,
                    y,
                    width,
                    height,
                    out.as_mut_ptr(),
                    &raw mut ow,
                    &raw mut oh,
                    &raw mut space,
                )
            };
            match rc {
                0 => Ok(ColorSample {
                    width: ow,
                    height: oh,
                    color_space: space,
                    rgba: out,
                }),
                6 => Err(SampleError::Stale),
                7 => Err(SampleError::Range),
                1 | 2 | 3 | 5 => Err(SampleError::Unavailable),
                _ => Err(SampleError::BadArgument),
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (key, x, y, width, height);
            Err(SampleError::Unavailable)
        }
    }

    /// 当前呈现帧 key（无则空串）。
    #[must_use]
    pub fn current_key(&self) -> String {
        #[cfg(target_os = "macos")]
        unsafe {
            let ptr = lc_photo_view_current_key(self.handle);
            if ptr.is_null() {
                String::new()
            } else {
                core::ffi::CStr::from_ptr(ptr)
                    .to_string_lossy()
                    .into_owned()
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            String::new()
        }
    }
}

#[cfg(target_os = "macos")]
impl Drop for PhotoLayer {
    #[allow(
        unsafe_code,
        reason = "句柄由 create 返回的 retained 对象持有，只在 Drop 释放一次"
    )]
    fn drop(&mut self) {
        unsafe { lc_photo_view_destroy(self.handle) };
    }
}
