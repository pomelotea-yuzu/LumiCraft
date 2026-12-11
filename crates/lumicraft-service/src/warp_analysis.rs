//! C16 · 形变几何分析供应者（平台观测 → 规范锚点）。
//!
//! 平台只交付有界归一化观测点（人脸五点 + 肩髋四点）与置信度；五个规范锚点的
//! 派生是纯函数、可注入供应者、可用合成观测测试。不读档库、不读方案、不推理多候选。

use std::fmt::Debug;
use std::sync::Arc;

use lumicraft_core::{WARP_FEATURE_COUNT, WarpAnchor, WarpFeature, WarpObject, geometry::Point};

use crate::error::ServiceError;
use crate::person::ProxyImage;

/// 归一化观测点编号（ Vision 原点左下，派生时翻成 S 的左上原点）。
pub const P_LEFT_EYE: u32 = 0;
pub const P_RIGHT_EYE: u32 = 1;
pub const P_NOSE: u32 = 2;
pub const P_LIPS: u32 = 3;
pub const P_JAW: u32 = 4;
pub const P_LEFT_SHOULDER: u32 = 5;
pub const P_RIGHT_SHOULDER: u32 = 6;
pub const P_LEFT_HIP: u32 = 7;
pub const P_RIGHT_HIP: u32 = 8;

/// 一个归一化观测点。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WarpObservation {
    pub part: u32,
    /// 归一化坐标，原点左下（Vision 约定）。
    pub x: f64,
    pub y: f64,
    pub confidence: f64,
}

/// 平台适配只吃方向已校正的有界代理；只交付有界观测点。
pub trait WarpProvider: Send + Sync + Debug {
    fn version(&self) -> String;

    /// 返回归一化观测点；多脸/多身体、不可归属或置信不足都明确拒绝。
    ///
    /// # Errors
    /// 平台不可用、无脸、多人或观测不足。
    fn observe(&self, proxy: &ProxyImage) -> Result<Vec<WarpObservation>, ServiceError>;
}

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
#[link(name = "lc_vision_bridge", kind = "static")]
unsafe extern "C" {
    fn lc_vision_warp_observe(
        rgba: *const u8,
        width: u32,
        height: u32,
        capacity: u32,
        out: *mut NativePoint,
        out_count: *mut u32,
        face_count: *mut u32,
        body_count: *mut u32,
        revision: *mut u32,
    ) -> i32;
    fn lc_vision_warp_capabilities(revision: *mut u32) -> i32;
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct NativePoint {
    x: f32,
    y: f32,
    confidence: f32,
    part: u32,
}

/// 系统 Vision 供应者。
#[derive(Debug, Clone, Copy)]
pub struct VisionWarpProvider;

impl VisionWarpProvider {
    #[must_use]
    pub fn version() -> String {
        let mut revision = 0u32;
        #[cfg(target_os = "macos")]
        {
            #[allow(unsafe_code)]
            unsafe {
                let _ = lc_vision_warp_capabilities(std::ptr::from_mut(&mut revision));
            }
        }
        format!("vision.warp.rev{revision}|body_pose.1")
    }

    #[must_use]
    pub fn available() -> bool {
        let mut revision = 0u32;
        #[cfg(target_os = "macos")]
        {
            #[allow(unsafe_code)]
            unsafe {
                lc_vision_warp_capabilities(std::ptr::from_mut(&mut revision)) == 0 && revision > 0
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = revision;
            false
        }
    }
}

impl WarpProvider for VisionWarpProvider {
    fn version(&self) -> String {
        Self::version()
    }

    fn observe(&self, proxy: &ProxyImage) -> Result<Vec<WarpObservation>, ServiceError> {
        if !Self::available() {
            return Err(ServiceError::Fault("warp.provider_unavailable"));
        }
        #[cfg(target_os = "macos")]
        {
            const CAP: u32 = 16;
            let mut points = [NativePoint {
                x: 0.0,
                y: 0.0,
                confidence: 0.0,
                part: 0,
            }; CAP as usize];
            let (mut count, mut faces, mut bodies, mut revision) = (0u32, 0u32, 0u32, 0u32);
            #[allow(unsafe_code)]
            let code = unsafe {
                lc_vision_warp_observe(
                    proxy.rgba.as_ptr(),
                    proxy.width,
                    proxy.height,
                    CAP,
                    points.as_mut_ptr(),
                    std::ptr::from_mut(&mut count),
                    std::ptr::from_mut(&mut faces),
                    std::ptr::from_mut(&mut bodies),
                    std::ptr::from_mut(&mut revision),
                )
            };
            let _ = revision;
            match code {
                0 => {}
                1 => return Err(ServiceError::Fault("warp.provider_unavailable")),
                2 => return Err(ServiceError::Fault("warp.no_face")),
                4 => return Err(ServiceError::Fault("warp.insufficient")),
                5 => return Err(ServiceError::Fault("warp.multiple_people")),
                _ => return Err(ServiceError::Fault("warp.observe_failed")),
            }
            let observed = points[..count as usize]
                .iter()
                .map(|p| WarpObservation {
                    part: p.part,
                    x: f64::from(p.x),
                    y: f64::from(p.y),
                    confidence: f64::from(p.confidence),
                })
                .collect::<Vec<_>>();
            derive_anchors(&observed, (proxy.width, proxy.height))
                .map_err(|c| ServiceError::Fault(c.0))?;
            Ok(observed)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = proxy;
            Err(ServiceError::Fault("warp.provider_unavailable"))
        }
    }
}

/// 置信门：脸点低于此值、髋低于此值都拒绝（髋偏低是已知缺口，不冒充通过）。
const FACE_CONFIDENCE_GATE: f64 = 0.5;
const HIP_CONFIDENCE_GATE: f64 = 0.2;

/// 稳定错误码，供服务映射到 `ServiceError::Fault`。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeriveFailure(pub &'static str);

/// 从归一化观测派生五个规范锚点（纯函数，可合成观测测试）。
///
/// 坐标翻成 S 的左上原点（`y = (1 - yn) * h`）。面部四锚以眼距为尺度设半径；
/// 腰身锚以肩髋中点为中心、肩轴为横轴、腰宽为尺度，髋置信不足直接拒绝。
///
/// # Errors
/// 观测缺项、置信不足或锚点形状不合法。
#[allow(
    clippy::too_many_lines,
    reason = "五锚派生按面部四锚+腰身锚顺序展开，拆开反而丢失尺度共享"
)]
pub fn derive_anchors(
    observations: &[WarpObservation],
    source: (u32, u32),
) -> Result<WarpObject, DeriveFailure> {
    let (w, h) = (f64::from(source.0), f64::from(source.1));
    if w <= 0.0 || h <= 0.0 {
        return Err(DeriveFailure("warp.bad_source"));
    }
    let mut slots: [Option<WarpObservation>; 9] = Default::default();
    for obs in observations {
        if obs.part < 9 && obs.x.is_finite() && obs.y.is_finite() {
            let slot = &mut slots[obs.part as usize];
            if slot.is_none_or(|old| obs.confidence > old.confidence) {
                *slot = Some(*obs);
            }
        }
    }
    let face = |index: usize| -> Result<WarpObservation, DeriveFailure> {
        let obs = slots[index].ok_or(DeriveFailure("warp.insufficient"))?;
        if obs.confidence < FACE_CONFIDENCE_GATE {
            return Err(DeriveFailure("warp.face_confidence"));
        }
        Ok(obs)
    };
    let left_eye = face(P_LEFT_EYE as usize)?;
    let right_eye = face(P_RIGHT_EYE as usize)?;
    let nose = face(P_NOSE as usize)?;
    let lips = face(P_LIPS as usize)?;
    let jaw = face(P_JAW as usize)?;

    // 翻到 S 像素坐标（左上原点、连续中心 i+0.5）。
    let px = |o: &WarpObservation| Point::new(o.x * w, (1.0 - o.y) * h);
    let eye_l = px(&left_eye);
    let eye_r = px(&right_eye);
    let eye_span = (eye_r.x - eye_l.x).abs().max(1.0);
    let face_axis = if eye_r.x >= eye_l.x {
        [1.0, 0.0]
    } else {
        [-1.0, 0.0]
    };
    let face_inner = eye_span * 0.9;
    let face_outer = eye_span * 1.8;
    let eye_center = Point::new(
        f64::midpoint(eye_l.x, eye_r.x),
        f64::midpoint(eye_l.y, eye_r.y),
    );
    let nose_center = px(&nose);
    let lips_center = px(&lips);
    let jaw_center = px(&jaw);

    let mut object = WarpObject::neutral();
    let anchor = |feature, center, inner, outer| WarpAnchor {
        feature,
        center,
        axis: face_axis,
        inner,
        outer,
    };
    object.anchors.push(anchor(
        WarpFeature::EyeSize,
        eye_center,
        face_inner,
        face_outer,
    ));
    object.anchors.push(anchor(
        WarpFeature::NoseWidth,
        nose_center,
        face_inner,
        face_outer,
    ));
    object.anchors.push(anchor(
        WarpFeature::MouthWidth,
        lips_center,
        face_inner,
        face_outer,
    ));
    object.anchors.push(anchor(
        WarpFeature::JawWidth,
        jaw_center,
        face_inner * 1.2,
        face_outer * 1.2,
    ));

    // 腰身：需要两侧肩与髋，髋置信门单独把关。
    let joint = |index: usize, gate: f64| -> Result<WarpObservation, DeriveFailure> {
        let obs = slots[index].ok_or(DeriveFailure("warp.no_body"))?;
        if obs.confidence < gate {
            return Err(DeriveFailure("warp.hip_confidence"));
        }
        Ok(obs)
    };
    let ls = joint(P_LEFT_SHOULDER as usize, FACE_CONFIDENCE_GATE)?;
    let rs = joint(P_RIGHT_SHOULDER as usize, FACE_CONFIDENCE_GATE)?;
    let lh = joint(P_LEFT_HIP as usize, HIP_CONFIDENCE_GATE)?;
    let rh = joint(P_RIGHT_HIP as usize, HIP_CONFIDENCE_GATE)?;
    let shoulder_l = px(&ls);
    let shoulder_r = px(&rs);
    let hip_l = px(&lh);
    let hip_r = px(&rh);
    let shoulder_span = (shoulder_r.x - shoulder_l.x).abs().max(1.0);
    let waist_span = (hip_r.x - hip_l.x).abs().max(1.0);
    let waist_center = Point::new(
        f64::midpoint(hip_l.x, hip_r.x),
        f64::midpoint(
            f64::midpoint(shoulder_l.y, shoulder_r.y),
            f64::midpoint(hip_l.y, hip_r.y),
        ),
    );
    let waist_axis = if shoulder_r.x >= shoulder_l.x {
        [1.0, 0.0]
    } else {
        [-1.0, 0.0]
    };
    object.anchors.push(WarpAnchor {
        feature: WarpFeature::WaistWidth,
        center: waist_center,
        axis: waist_axis,
        inner: waist_span * 0.5,
        outer: waist_span.max(shoulder_span) * 0.9,
    });

    if object.anchors.len() != WARP_FEATURE_COUNT {
        return Err(DeriveFailure("warp.feature_count"));
    }
    object
        .compile()
        .map_err(|_| DeriveFailure("warp.invalid_object"))?;
    Ok(object)
}

/// 测试供应者：直接交出预置观测，供无平台测试跑通候选→确认链路。
#[derive(Debug, Clone)]
pub struct TestWarpProvider {
    version: String,
    observations: Vec<WarpObservation>,
}

impl TestWarpProvider {
    #[must_use]
    pub fn new(version: impl Into<String>, observations: Vec<WarpObservation>) -> Self {
        Self {
            version: version.into(),
            observations,
        }
    }
}

impl WarpProvider for TestWarpProvider {
    fn version(&self) -> String {
        self.version.clone()
    }

    fn observe(&self, _proxy: &ProxyImage) -> Result<Vec<WarpObservation>, ServiceError> {
        if self.observations.is_empty() {
            return Err(ServiceError::Fault("warp.no_face"));
        }
        // 派生合法性在此就核一次，坏夹具不进入候选。
        derive_anchors(&self.observations, (100, 100)).map_err(|c| ServiceError::Fault(c.0))?;
        Ok(self.observations.clone())
    }
}

/// 一组"标准正面"合成观测，供测试与本地联调使用。
#[must_use]
pub fn synthetic_front_observations() -> Vec<WarpObservation> {
    let obs = |part, x, y, confidence| WarpObservation {
        part,
        x,
        y,
        confidence,
    };
    vec![
        obs(P_LEFT_EYE, 0.44, 0.62, 0.95),
        obs(P_RIGHT_EYE, 0.56, 0.62, 0.95),
        obs(P_NOSE, 0.50, 0.55, 0.9),
        obs(P_LIPS, 0.50, 0.49, 0.9),
        obs(P_JAW, 0.50, 0.40, 0.9),
        obs(P_LEFT_SHOULDER, 0.40, 0.30, 0.8),
        obs(P_RIGHT_SHOULDER, 0.60, 0.30, 0.8),
        obs(P_LEFT_HIP, 0.44, 0.20, 0.6),
        obs(P_RIGHT_HIP, 0.56, 0.20, 0.6),
    ]
}

/// 查询 Vision 供应者版本（供 capabilities 命令）。
#[must_use]
pub fn vision_version() -> String {
    VisionWarpProvider::version()
}

/// 查询平台可用性。
#[must_use]
pub fn vision_available() -> bool {
    VisionWarpProvider::available()
}

/// 供服务注入的供应者持有类型。
pub type SharedWarpProvider = Arc<dyn WarpProvider>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthetic_observations_derive_five_valid_anchors() {
        let object = derive_anchors(&synthetic_front_observations(), (1000, 1000)).unwrap();
        assert_eq!(object.anchors.len(), WARP_FEATURE_COUNT);
        assert!(
            !object.is_effective(),
            "derived geometry holds neutral controls"
        );
        // S 坐标：眼中心 y 在 0.38*1000 附近（Vision y 翻转）
        let eye = &object.anchors[WarpFeature::EyeSize.index()];
        assert!((eye.center.x - 500.0).abs() < 1e-6);
        assert!((eye.center.y - 380.0).abs() < 1e-6);
        assert!(eye.outer > eye.inner && eye.inner > 0.0);
        // 腰身中心低于肩、高于髋之间
        let waist = &object.anchors[WarpFeature::WaistWidth.index()];
        assert!((waist.center.x - 500.0).abs() < 1e-6);
        assert!(waist.outer > waist.inner);
    }

    #[test]
    fn low_confidence_hips_are_rejected() {
        let mut obs = synthetic_front_observations();
        obs[P_LEFT_HIP as usize].confidence = 0.05;
        assert!(derive_anchors(&obs, (1000, 1000)).is_err());
    }

    #[test]
    fn missing_face_point_is_rejected() {
        let obs: Vec<_> = synthetic_front_observations()
            .into_iter()
            .filter(|o| o.part != P_NOSE)
            .collect();
        assert!(derive_anchors(&obs, (1000, 1000)).is_err());
    }

    #[test]
    fn multiple_observations_per_part_keep_highest_confidence() {
        let mut obs = synthetic_front_observations();
        obs.push(WarpObservation {
            part: P_NOSE,
            x: 0.9,
            y: 0.9,
            confidence: 0.1,
        });
        let object = derive_anchors(&obs, (1000, 1000)).unwrap();
        let nose = &object.anchors[WarpFeature::NoseWidth.index()];
        assert!(
            (nose.center.x - 500.0).abs() < 1e-6,
            "low-confidence duplicate must not win"
        );
    }
}
