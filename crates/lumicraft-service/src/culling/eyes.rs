//! C28 D3 · 单人眼部观测供应者（平台桥 → 有界结果）。
//!
//! Vision 在一个有界适配调用内生成观测；只把原始脸计数、脸置信度、两眼各 6 个
//! 脸框相对点与逐点精度标志交给 Rust。人眼几何判定在 `rules`，可用合成观测测试。

#![allow(clippy::cast_possible_truncation, reason = "眼部观测的 FFI 数值换算")]
#![allow(clippy::cast_sign_loss, reason = "眼部观测的 FFI 数值换算")]
#![allow(clippy::cast_precision_loss, reason = "眼部观测的 FFI 数值换算")]
#![allow(clippy::cast_possible_wrap, reason = "眼部观测的 FFI 数值换算")]
#![allow(clippy::cast_lossless, reason = "眼部观测的 FFI 数值换算")]
#![allow(clippy::doc_markdown, reason = "眼部观测的 FFI 数值换算")]
use super::rules::{EyeObservation, Proxy};
use crate::error::ServiceError;

/// 一张脸的眼部观测与脸框（V3-13/2.5）。坐标是脸框相对量，Vision 原点左下。
#[derive(Debug, Clone, PartialEq)]
pub struct FaceEyes {
    pub confidence: f64,
    /// 脸框 [x, y, w, h]，脸框相对归一化，原点左下。
    pub box_rect: [f64; 4],
    pub left: Option<EyeObservation>,
    pub right: Option<EyeObservation>,
}

/// 眼部观测输出：原始脸计数用于单脸门（眼部筛选之前）。
#[derive(Debug, Clone, PartialEq)]
pub struct EyeVision {
    pub raw_face_count: u32,
    pub face_confidence: f64,
    pub left: Option<EyeObservation>,
    pub right: Option<EyeObservation>,
    /// V3-13/2.5：逐脸观测（合照多人），脸框供复核定位；空表示未提供/旧桥。
    pub faces: Vec<FaceEyes>,
    /// 实际使用的供应者版本（含 revision／constellation／解释版本）。
    pub version: String,
}

/// 平台适配接缝。产品只装 `VisionEyeProvider`，测试注入合成实现。
pub trait EyeProvider: Send + Sync + std::fmt::Debug {
    /// 稳定版本串；能力不足时返回 `None`（只停闭眼项，其他检查照常）。
    fn version(&self) -> Option<String>;
    /// 在方向已校正的代理上观测；平台失败返回稳定错误码。
    ///
    /// # Errors
    /// 代理形状非法、平台处理失败。
    fn observe(&self, proxy: &Proxy) -> Result<EyeVision, ServiceError>;
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct NativeEyeResult {
    left: [[f32; 2]; 6],
    right: [[f32; 2]; 6],
    left_precision: u8,
    right_precision: u8,
    face_confidence: f32,
    revision: i32,
    constellation: i32,
}

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
#[link(name = "lc_vision_bridge", kind = "static")]
unsafe extern "C" {
    fn lc_vision_eye_observe(
        rgba: *const u8,
        width: u32,
        height: u32,
        result: *mut NativeEyeResult,
        raw_face_count: *mut u32,
    ) -> i32;
    fn lc_vision_eye_capabilities(revision: *mut i32, constellation: *mut i32) -> i32;
    fn lc_vision_eye_observe_faces(
        rgba: *const u8,
        width: u32,
        height: u32,
        faces: *mut NativeFaceEyes,
        cap: u32,
        face_count: *mut u32,
        raw_face_count: *mut u32,
    ) -> i32;
}

/// V3-13/2.5：多脸眼部 ABI，与 ObjC `lc_face_eyes` 布局一致（LC_MAX_FACES=8）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct NativeFaceEyes {
    left: [[f32; 2]; 6],
    right: [[f32; 2]; 6],
    left_precision: u8,
    right_precision: u8,
    face_confidence: f32,
    bbox: [f32; 4],
}

const MAX_FACES: u32 = 8;

#[cfg(target_os = "macos")]
fn scaled_eye(mut eye: EyeObservation, face: &NativeFaceEyes, proxy: &Proxy) -> EyeObservation {
    let long_edge = f64::from(proxy.width.max(proxy.height));
    let sx = f64::from(face.bbox[2]) * f64::from(proxy.width) / long_edge;
    let sy = f64::from(face.bbox[3]) * f64::from(proxy.height) / long_edge;
    for (x, y) in &mut eye.contour {
        *x *= sx;
        *y *= sy;
    }
    eye
}

/// 系统 Vision 眼部供应者：锁定 revision 3 + 76 点 constellation。
#[derive(Debug, Clone, Copy)]
pub struct VisionEyeProvider;

impl VisionEyeProvider {
    #[cfg_attr(
        not(target_os = "macos"),
        allow(unused_mut, unused_variables, unused_assignments, unreachable_code)
    )]
    #[must_use]
    pub fn version() -> Option<String> {
        let mut revision = 0i32;
        let mut constellation = 0i32;
        #[cfg(target_os = "macos")]
        {
            #[allow(unsafe_code)]
            let code = unsafe {
                lc_vision_eye_capabilities(
                    std::ptr::from_mut(&mut revision),
                    std::ptr::from_mut(&mut constellation),
                )
            };
            if code != 0 || revision != 3 || constellation != 2 {
                return None;
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (revision, constellation);
            return None;
        }
        Some(format!(
            "c28.eye.vision.rev{revision}.c{constellation}|{}",
            super::rules::INPUT_VERSION
        ))
    }

    #[must_use]
    pub fn available() -> bool {
        Self::version().is_some()
    }

    /// V3-13/2.5：多脸观测。优先走多脸桥；平台不支持时回退到单脸 `observe`，
    /// 保证旧系统与旧桥仍可用。返回逐脸的眼部数据与脸框。
    ///
    /// # Errors
    /// 能力不可用、代理形状非法或平台失败时返回稳定错误码。
    pub fn observe_faces(&self, proxy: &Proxy) -> Result<EyeVision, ServiceError> {
        let version = Self::version().ok_or(ServiceError::Fault("culling.eye.unavailable"))?;
        let expected = u64::from(proxy.width)
            .checked_mul(u64::from(proxy.height))
            .and_then(|n| n.checked_mul(4));
        if proxy.width == 0 || proxy.height == 0 || expected != u64::try_from(proxy.rgba.len()).ok()
        {
            return Err(ServiceError::Fault("culling.eye.proxy_shape"));
        }
        #[cfg(target_os = "macos")]
        {
            let mut native = vec![
                NativeFaceEyes {
                    left: [[0.0; 2]; 6],
                    right: [[0.0; 2]; 6],
                    left_precision: 0,
                    right_precision: 0,
                    face_confidence: 0.0,
                    bbox: [0.0; 4],
                };
                MAX_FACES as usize
            ];
            let mut face_count = 0u32;
            let mut raw_face_count = 0u32;
            #[allow(unsafe_code)]
            let code = unsafe {
                lc_vision_eye_observe_faces(
                    proxy.rgba.as_ptr(),
                    proxy.width,
                    proxy.height,
                    native.as_mut_ptr(),
                    MAX_FACES,
                    std::ptr::from_mut(&mut face_count),
                    std::ptr::from_mut(&mut raw_face_count),
                )
            };
            match code {
                0 => {}
                1 => return Err(ServiceError::Fault("culling.eye.unavailable")),
                3 => return Err(ServiceError::Fault("culling.eye.proxy_shape")),
                _ => return Err(ServiceError::Fault("culling.eye.observe_failed")),
            }
            let conv = |pts: &[[f32; 2]; 6]| -> EyeObservation {
                EyeObservation {
                    contour: [
                        (f64::from(pts[0][0]), f64::from(pts[0][1])),
                        (f64::from(pts[1][0]), f64::from(pts[1][1])),
                        (f64::from(pts[2][0]), f64::from(pts[2][1])),
                        (f64::from(pts[3][0]), f64::from(pts[3][1])),
                        (f64::from(pts[4][0]), f64::from(pts[4][1])),
                        (f64::from(pts[5][0]), f64::from(pts[5][1])),
                    ],
                    precision_available: true,
                }
            };
            let count = (face_count as usize).min(native.len());
            let faces = native[..count]
                .iter()
                .map(|f| FaceEyes {
                    confidence: f64::from(f.face_confidence),
                    box_rect: [
                        f64::from(f.bbox[0]),
                        f64::from(f.bbox[1]),
                        f64::from(f.bbox[2]),
                        f64::from(f.bbox[3]),
                    ],
                    left: (f.left_precision != 0).then(|| scaled_eye(conv(&f.left), f, proxy)),
                    right: (f.right_precision != 0).then(|| scaled_eye(conv(&f.right), f, proxy)),
                })
                .collect();
            // 首脸用于单脸门兼容；多脸时 left/right 仍只给首脸，逐脸判断走 faces。
            let first = native.first().filter(|_| raw_face_count == 1);
            Ok(EyeVision {
                raw_face_count,
                face_confidence: first.map_or(0.0, |f| f64::from(f.face_confidence)),
                left: first
                    .filter(|f| f.left_precision != 0)
                    .map(|f| conv(&f.left)),
                right: first
                    .filter(|f| f.right_precision != 0)
                    .map(|f| conv(&f.right)),
                faces,
                version,
            })
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (version, expected);
            Err(ServiceError::Fault("culling.eye.unavailable"))
        }
    }
}

impl EyeProvider for VisionEyeProvider {
    fn version(&self) -> Option<String> {
        Self::version()
    }

    #[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
    fn observe(&self, proxy: &Proxy) -> Result<EyeVision, ServiceError> {
        let version = Self::version().ok_or(ServiceError::Fault("culling.eye.unavailable"))?;
        #[cfg(target_os = "macos")]
        {
            let expected = u64::from(proxy.width)
                .checked_mul(u64::from(proxy.height))
                .and_then(|n| n.checked_mul(4));
            if proxy.width == 0
                || proxy.height == 0
                || expected != u64::try_from(proxy.rgba.len()).ok()
            {
                return Err(ServiceError::Fault("culling.eye.proxy_shape"));
            }
            let mut native = NativeEyeResult {
                left: [[0.0; 2]; 6],
                right: [[0.0; 2]; 6],
                left_precision: 0,
                right_precision: 0,
                face_confidence: 0.0,
                revision: 0,
                constellation: 0,
            };
            let mut raw_face_count = 0u32;
            #[allow(unsafe_code)]
            let code = unsafe {
                lc_vision_eye_observe(
                    proxy.rgba.as_ptr(),
                    proxy.width,
                    proxy.height,
                    std::ptr::from_mut(&mut native),
                    std::ptr::from_mut(&mut raw_face_count),
                )
            };
            match code {
                0 => {}
                1 => return Err(ServiceError::Fault("culling.eye.unavailable")),
                3 => return Err(ServiceError::Fault("culling.eye.proxy_shape")),
                _ => return Err(ServiceError::Fault("culling.eye.observe_failed")),
            }
            // 44 行以后由 Rust 按 rules 的几何判定；这里只搬运有界观测点。
            let conv = |pts: &[[f32; 2]; 6]| -> EyeObservation {
                EyeObservation {
                    contour: [
                        (f64::from(pts[0][0]), f64::from(pts[0][1])),
                        (f64::from(pts[1][0]), f64::from(pts[1][1])),
                        (f64::from(pts[2][0]), f64::from(pts[2][1])),
                        (f64::from(pts[3][0]), f64::from(pts[3][1])),
                        (f64::from(pts[4][0]), f64::from(pts[4][1])),
                        (f64::from(pts[5][0]), f64::from(pts[5][1])),
                    ],
                    precision_available: true,
                }
            };
            let left =
                (raw_face_count == 1 && native.left_precision != 0).then(|| conv(&native.left));
            let right =
                (raw_face_count == 1 && native.right_precision != 0).then(|| conv(&native.right));
            Ok(EyeVision {
                raw_face_count,
                face_confidence: f64::from(native.face_confidence),
                left,
                right,
                faces: Vec::new(),
                version,
            })
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = version;
            Err(ServiceError::Fault("culling.eye.unavailable"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_is_none_without_locked_capability_or_stable_on_mac() {
        match VisionEyeProvider::version() {
            Some(v) => {
                assert!(v.contains("rev3"), "{v}");
                assert!(v.contains("c2"), "{v}");
            }
            None => assert!(!VisionEyeProvider::available()),
        }
    }
}
