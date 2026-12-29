//! V3-19 · 原生 EDR 呈现视图的 Rust 句柄（macOS）。
//!
//! 本模块只包一层 ObjC 桥接（`edr_view_bridge.m`）：查询屏幕 headroom、创建承载
//! `CAMetalLayer` 的 NSView 句柄、上传扩展线性 RGBA16Float 帧、放置与隐藏。
//! 不持有 Tauri 窗口、不读源路径、不参与成像身份；布局坐标由调用方（WebView 侧）
//! 换算后传入。非 macOS 构建返回不可用，不伪造呈现能力。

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
    reason = "NSView/CAMetalLayer/Metal 呈现是 Apple 框架 FFI 接缝；headroom 与 half 位换算均有界"
)]

use lumicraft_core::WorkingImage;

#[derive(Debug, Clone)]
pub struct EdrPixels {
    pub width: u32,
    pub height: u32,
    samples: std::sync::Arc<Vec<u16>>,
    _lease: std::sync::Arc<crate::budget::BudgetLease>,
}

impl crate::EditorService {
    pub(crate) fn edr_pixels(&self, image: &WorkingImage, headroom: f32) -> Option<EdrPixels> {
        if !headroom.is_finite() || headroom <= 1.0 {
            return None;
        }
        let (width, height) = (image.width(), image.height());
        let count = u64::from(width).checked_mul(u64::from(height))?;
        let lease = self
            .budget
            .try_acquire(crate::BudgetKind::PreviewFrame, count.checked_mul(8)?)
            .ok()?;
        let _work = self
            .budget
            .try_acquire(
                crate::BudgetKind::Work,
                (image.as_slice().len() as u64).checked_mul(4)?,
            )
            .ok()?;
        let mut mapped = image.clone();
        lumicraft_io::map_hdr_output(&mut mapped, lumicraft_io::HdrOutput::Edr(headroom));
        let mut samples = Vec::with_capacity(usize::try_from(count.checked_mul(4)?).ok()?);
        for row in mapped.as_slice().chunks_exact(mapped.stride()) {
            for pixel in row[..width as usize * 4].as_chunks::<4>().0 {
                let a = pixel[3].clamp(0.0, 1.0);
                samples.extend([pixel[0] * a, pixel[1] * a, pixel[2] * a, a].map(to_half_bits));
            }
        }
        Some(EdrPixels {
            width,
            height,
            samples: std::sync::Arc::new(samples),
            _lease: std::sync::Arc::new(lease),
        })
    }
}

/// 呈现状态稳定码。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EdrStatus {
    Ok,
    NoDevice,
    ViewFailed,
    PipelineFailed,
    BadArgument,
    UploadFailed,
}

#[cfg(target_os = "macos")]
unsafe extern "C-unwind" {
    fn lc_edr_potential_headroom() -> f64;
    fn lc_edr_current_headroom(screen_index: u32) -> f64;
    fn lc_edr_window_headroom(window: *mut core::ffi::c_void, potential: bool) -> f64;
    fn lc_window_display_info(window: *mut core::ffi::c_void, out: *mut LcDisplayInfo);
    fn lc_edr_view_create(scale: f64) -> *mut core::ffi::c_void;
    fn lc_edr_view_destroy(handle: *mut core::ffi::c_void);
    fn lc_edr_view_attach(handle: *mut core::ffi::c_void, host_view: *mut core::ffi::c_void);
    fn lc_edr_view_place(handle: *mut core::ffi::c_void, x: f64, y: f64, w: f64, h: f64);
    fn lc_edr_view_set_hidden(handle: *mut core::ffi::c_void, hidden: bool);
    fn lc_edr_view_show_probe(handle: *mut core::ffi::c_void, x: f64, y: f64, w: f64, h: f64);
    fn lc_edr_view_upload(
        handle: *mut core::ffi::c_void,
        samples: *const u16,
        w: u32,
        h: u32,
    ) -> i32;
    fn lc_edr_view_present_texture(
        handle: *mut core::ffi::c_void,
        preview_tex_handle: *mut core::ffi::c_void,
    ) -> i32;
}

#[repr(C)]
struct LcDisplayInfo {
    display_id: u32,
    width: f64,
    height: f64,
    scale: f64,
    potential_headroom: f64,
    current_headroom: f64,
    color_space: [u8; 64],
    valid: i32,
}

impl Default for LcDisplayInfo {
    fn default() -> Self {
        Self {
            display_id: 0,
            width: 0.0,
            height: 0.0,
            scale: 1.0,
            potential_headroom: 1.0,
            current_headroom: 1.0,
            color_space: [0; 64],
            valid: 0,
        }
    }
}

/// V4-12/9：窗口所属屏幕与显示配置快照；不可用时 `valid=false`（前端回退 sRGB SDR）。
#[derive(Debug, Clone, PartialEq)]
pub struct DisplayEnvironment {
    pub valid: bool,
    pub display_id: u32,
    pub width: f64,
    pub height: f64,
    pub scale_milli: u32,
    pub potential_headroom_milli: u32,
    pub current_headroom_milli: u32,
    pub color_space: String,
    pub signature: String,
}

impl DisplayEnvironment {
    #[must_use]
    pub fn unknown() -> Self {
        Self {
            valid: false,
            display_id: 0,
            width: 0.0,
            height: 0.0,
            scale_milli: 0,
            potential_headroom_milli: 1000,
            current_headroom_milli: 1000,
            color_space: String::new(),
            signature: "unknown".to_string(),
        }
    }
}

/// 显示环境签名：只由稳定的屏幕/配置属性组成（屏幕、尺寸、缩放、潜在 headroom、色域）。
/// 当前 headroom 会随系统 EDR 状态动态升降（弹出原生菜单、HDR 窗口等），
/// 不能作为换屏/配置变化判据，否则每次波动都会推进显示代次并撤下重绘造成闪烁。
fn display_signature(
    display_id: u32,
    width: f64,
    height: f64,
    scale_milli: u32,
    potential_headroom_milli: u32,
    color_space: &str,
) -> String {
    format!(
        "{}:{}x{}:{}:{}:{}",
        display_id,
        width.round() as i64,
        height.round() as i64,
        scale_milli,
        potential_headroom_milli,
        color_space
    )
}

/// 读取窗口所属屏幕的显示环境快照。非 macOS 或窗口未挂屏返回 `valid=false`。
#[must_use]
pub fn window_display_environment(window: *mut core::ffi::c_void) -> DisplayEnvironment {
    #[cfg(target_os = "macos")]
    {
        let mut raw = LcDisplayInfo::default();
        unsafe { lc_window_display_info(window, &raw mut raw) };
        if raw.valid == 0 {
            return DisplayEnvironment::unknown();
        }
        let color_space = unsafe { core::ffi::CStr::from_ptr(raw.color_space.as_ptr().cast()) }
            .to_string_lossy()
            .into_owned();
        let scale_milli = (raw.scale * 1000.0).round().max(0.0) as u32;
        let potential_headroom_milli = (raw.potential_headroom.max(1.0) * 1000.0).round() as u32;
        let current_headroom_milli = (raw.current_headroom.max(1.0) * 1000.0).round() as u32;
        let signature = display_signature(
            raw.display_id,
            raw.width,
            raw.height,
            scale_milli,
            potential_headroom_milli,
            &color_space,
        );
        DisplayEnvironment {
            valid: true,
            display_id: raw.display_id,
            width: raw.width,
            height: raw.height,
            scale_milli,
            potential_headroom_milli,
            current_headroom_milli,
            color_space,
            signature,
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = window;
        DisplayEnvironment::unknown()
    }
}

/// Read the actual or potential EDR capability of the calling window's current screen.
#[must_use]
pub fn window_headroom(window: *mut core::ffi::c_void, potential: bool) -> f32 {
    #[cfg(target_os = "macos")]
    {
        unsafe { lc_edr_window_headroom(window, potential) as f32 }.max(1.0)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (window, potential);
        1.0
    }
}

/// 潜在 EDR headroom（屏幕支持的最大值）；无可用屏幕为 1。
#[must_use]
pub fn potential_headroom() -> f32 {
    #[cfg(target_os = "macos")]
    {
        unsafe { lc_edr_potential_headroom() as f32 }
    }
    #[cfg(not(target_os = "macos"))]
    {
        1.0
    }
}

/// 当前屏幕 EDR headroom（14+ 有效，否则回退潜在值）。
#[must_use]
pub fn current_headroom(screen_index: u32) -> f32 {
    #[cfg(target_os = "macos")]
    {
        unsafe { lc_edr_current_headroom(screen_index) as f32 }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = screen_index;
        1.0
    }
}

/// 原生 EDR 视图句柄。Drop 时释放 ObjC 对象。
///
/// Send/Sync：句柄只在 Tauri 命令（主线程、串行）里访问，不跨线程并发调用；
/// 裸指针本身不携带共享可变状态，交由调用方保证主线程约束。
pub struct EdrView {
    #[cfg(target_os = "macos")]
    handle: *mut core::ffi::c_void,
    #[cfg(not(target_os = "macos"))]
    handle: core::marker::PhantomData<()>,
}

#[allow(unsafe_code, reason = "NSView 句柄仅在 Tauri 主线程命令里串行访问")]
unsafe impl Send for EdrView {}

#[allow(unsafe_code, reason = "NSView 句柄仅在 Tauri 主线程命令里串行访问")]
unsafe impl Sync for EdrView {}

impl core::fmt::Debug for EdrView {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("EdrView")
    }
}

impl EdrView {
    /// Submit a prepared, budgeted frame to the native view.
    ///
    /// # Errors
    /// The view cannot allocate or present a drawable.
    pub fn present(&self, frame: &EdrPixels) -> Result<(), EdrStatus> {
        #[cfg(target_os = "macos")]
        {
            let code = unsafe {
                lc_edr_view_upload(
                    self.handle,
                    frame.samples.as_ptr(),
                    frame.width,
                    frame.height,
                )
            };
            if code == 0 {
                Ok(())
            } else {
                Err(EdrStatus::UploadFailed)
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = &frame.samples;
            Err(EdrStatus::NoDevice)
        }
    }
    /// Present a GPU-converted EDR display texture directly (no per-frame CPU upload).
    ///
    /// # Errors
    /// The view cannot allocate or present a drawable.
    pub fn present_native(
        &self,
        texture: &crate::preview_metal::NativeTexture,
    ) -> Result<(), EdrStatus> {
        #[cfg(target_os = "macos")]
        {
            let code = unsafe { lc_edr_view_present_texture(self.handle, texture.raw_handle()) };
            match code {
                0 => Ok(()),
                1 => Err(EdrStatus::NoDevice),
                2 => Err(EdrStatus::ViewFailed),
                3 => Err(EdrStatus::PipelineFailed),
                4 => Err(EdrStatus::BadArgument),
                _ => Err(EdrStatus::UploadFailed),
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = texture;
            Err(EdrStatus::NoDevice)
        }
    }

    /// 创建视图；`scale` 为 backing scale factor（DPR）。平台不支持或设备失败返回 `None`。
    #[must_use]
    pub fn create(scale: f32) -> Option<Self> {
        #[cfg(target_os = "macos")]
        {
            let handle = unsafe { lc_edr_view_create(f64::from(scale)) };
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

    /// 挂到宿主内容视图（Tauri WebView 的 ns_view）。`host_view` 是 NSView 指针。
    pub fn attach(&self, host_view: *mut core::ffi::c_void) {
        #[cfg(target_os = "macos")]
        unsafe {
            lc_edr_view_attach(self.handle, host_view)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = host_view;
        }
    }

    /// Place the view using top-left CSS points in the hosting window.
    pub fn place(&self, x: f32, y: f32, width: f32, height: f32) {
        #[cfg(target_os = "macos")]
        unsafe {
            lc_edr_view_place(
                self.handle,
                f64::from(x),
                f64::from(y),
                f64::from(width),
                f64::from(height),
            )
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (x, y, width, height);
        }
    }

    /// 显示/隐藏原生层（移出画布、弹层、模式切换时及时撤下）。
    pub fn set_hidden(&self, hidden: bool) {
        #[cfg(target_os = "macos")]
        unsafe {
            lc_edr_view_set_hidden(self.handle, hidden)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = hidden;
        }
    }

    /// 显示透明探测层以维持 AppKit 对窗口 EDR headroom 的更新；清掉旧帧可见内容。
    pub fn show_probe(&self, x: f32, y: f32, width: f32, height: f32) {
        #[cfg(target_os = "macos")]
        unsafe {
            lc_edr_view_show_probe(
                self.handle,
                f64::from(x),
                f64::from(y),
                f64::from(width),
                f64::from(height),
            )
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (x, y, width, height);
        }
    }

    /// 上传扩展线性工作图帧，转为 RGBA16Float（主机序小端）交给原生层呈现。
    /// 超白与负通道原样保留；这里不做任何亮度或色域压缩（送显由系统按 headroom 处理）。
    ///
    /// # Errors
    /// 句柄失效、尺寸非法或原生上传失败时返回对应 [`EdrStatus`]。
    pub fn upload(&self, image: &WorkingImage) -> Result<(), EdrStatus> {
        #[cfg(target_os = "macos")]
        {
            if self.handle.is_null() {
                return Err(EdrStatus::ViewFailed);
            }
            let width = image.width();
            let height = image.height();
            if width == 0 || height == 0 {
                return Err(EdrStatus::BadArgument);
            }
            let mut samples = Vec::with_capacity(width as usize * height as usize * 4);
            let stride = image.stride();
            let data = image.as_slice();
            for y in 0..height as usize {
                let row = &data[y * stride..y * stride + width as usize * 4];
                for &v in row {
                    samples.push(to_half_bits(v));
                }
            }
            let code = unsafe { lc_edr_view_upload(self.handle, samples.as_ptr(), width, height) };
            match code {
                0 => Ok(()),
                1 => Err(EdrStatus::NoDevice),
                2 => Err(EdrStatus::ViewFailed),
                3 => Err(EdrStatus::PipelineFailed),
                4 => Err(EdrStatus::BadArgument),
                5 => Err(EdrStatus::UploadFailed),
                _ => Err(EdrStatus::UploadFailed),
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = image;
            Err(EdrStatus::NoDevice)
        }
    }

    /// 供宿主把原生视图挂到窗口：返回不透明句柄指针。
    #[cfg(target_os = "macos")]
    #[must_use]
    pub fn raw_handle(&self) -> *mut core::ffi::c_void {
        self.handle
    }
}

#[cfg(target_os = "macos")]
impl Drop for EdrView {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe { lc_edr_view_destroy(self.handle) };
            self.handle = core::ptr::null_mut();
        }
    }
}

/// 把 f32 转成 IEEE-754 binary16 位模式（小端主机序可直接喂给 RGBA16Float 纹理）。
/// 工作图里的超白值先按 half 编码，保留可区分层次；负通道保留符号。
fn to_half_bits(value: f32) -> u16 {
    let bits = value.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xFF) as i32 - 127 + 15;
    let mantissa = bits & 0x7F_FFFF;
    if exp <= 0 {
        if exp < -10 {
            return sign;
        }
        let m = mantissa | 0x80_0000;
        let shift = (14 - exp) as u32;
        let half_m = (m >> shift) as u16;
        return sign | half_m;
    }
    if exp >= 0x1F {
        // 溢出/NaN：钳到最大有限值或保持无穷。
        return sign | 0x7BFF;
    }
    sign | ((exp as u16) << 10) | ((mantissa >> 13) as u16)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headroom_is_at_least_one() {
        assert!(potential_headroom() >= 1.0);
        assert!(current_headroom(0) >= 1.0);
    }

    #[test]
    fn display_signature_tracks_display_without_dynamic_headroom() {
        let base = display_signature(1, 1512.0, 982.0, 2000, 16000, "Color LCD");
        assert_eq!(base, "1:1512x982:2000:16000:Color LCD");
        assert_ne!(
            base,
            display_signature(2, 1512.0, 982.0, 2000, 16000, "Color LCD")
        );
        assert_ne!(
            base,
            display_signature(1, 1512.0, 982.0, 2000, 16000, "Display P3")
        );
        assert_ne!(
            base,
            display_signature(1, 1728.0, 1117.0, 2000, 16000, "Color LCD")
        );
        assert_ne!(
            base,
            display_signature(1, 1512.0, 982.0, 2000, 4000, "Color LCD")
        );
    }

    #[test]
    fn half_bits_anchors() {
        assert_eq!(to_half_bits(0.0), 0x0000);
        assert_eq!(to_half_bits(1.0), 0x3C00);
        assert_eq!(to_half_bits(2.0), 0x4000);
        assert_eq!(to_half_bits(4.0), 0x4400);
        // 负通道保留符号
        assert_eq!(to_half_bits(-1.0) & 0x8000, 0x8000);
        // 超白 3.49 可表示（有限正值）
        let h = to_half_bits(3.49);
        assert!(h & 0x7C00 != 0x7C00, "不应溢出为无穷");
    }

    #[test]
    #[ignore = "NSView/CAMetalLayer 需主线程 GUI 上下文，GUI 走查另做"]
    #[cfg(target_os = "macos")]
    fn edr_view_creates_and_uploads_extended_frame() {
        let view = EdrView::create(2.0).expect("本机应能创建 EDR 视图");
        view.place(10.0, 20.0, 100.0, 80.0);
        view.set_hidden(false);
        let mut img = WorkingImage::zeros(4, 1).unwrap();
        img.set_pixel(0, 0, [0.5, 0.5, 0.5, 1.0]);
        img.set_pixel(1, 0, [1.0, 1.0, 1.0, 1.0]);
        img.set_pixel(2, 0, [2.0, 1.5, 1.0, 1.0]);
        img.set_pixel(3, 0, [-0.2, 0.4, 0.8, 1.0]);
        assert_eq!(view.upload(&img), Ok(()));
        view.set_hidden(true);
    }
}
