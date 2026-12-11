//! C16 · 形变几何分析供应者（平台观测 → 规范锚点）。
//!
//! 平台只交付有界归一化观测点（人脸五点 + 肩髋四点）与置信度；五个规范锚点的
//! 派生是纯函数、可注入供应者、可用合成观测测试。不读档库、不读方案、不推理多候选。

use std::fmt::Debug;
use std::sync::Arc;

use lumicraft_core::{WarpAnchor, WarpFeature, WarpObject, geometry::Point};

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
            let expected = u64::from(proxy.width)
                .checked_mul(u64::from(proxy.height))
                .and_then(|n| n.checked_mul(4));
            if proxy.width == 0
                || proxy.height == 0
                || expected != u64::try_from(proxy.rgba.len()).ok()
            {
                return Err(ServiceError::Fault("warp.proxy_shape"));
            }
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
                2 => return Err(ServiceError::Fault("warp.no_person")),
                4 => return Err(ServiceError::Fault("warp.insufficient")),
                5 => return Err(ServiceError::Fault("warp.multiple_people")),
                _ => return Err(ServiceError::Fault("warp.observe_failed")),
            }
            if faces > 1 || bodies > 1 {
                return Err(ServiceError::Fault("warp.multiple_people"));
            }
            let observed = points
                .get(..count as usize)
                .ok_or(ServiceError::Fault("warp.observation_capacity"))?
                .iter()
                .map(|p| WarpObservation {
                    part: p.part,
                    x: f64::from(p.x),
                    y: f64::from(p.y),
                    confidence: f64::from(p.confidence),
                })
                .collect::<Vec<_>>();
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

/// 从归一化观测派生可用部位。脸点和躯干分别验，不用另一组失败来否定当前组。
/// 输入歧义/截断和坏值整体拒绝，不能按置信度挑一个。
///
/// # Errors
/// 没有可信部位、观察损坏或锚点形状不合法。
pub fn derive_anchors(
    observations: &[WarpObservation],
    source: (u32, u32),
) -> Result<WarpObject, DeriveFailure> {
    if source.0 == 0 || source.1 == 0 {
        return Err(DeriveFailure("warp.bad_source"));
    }
    let mut slots: [Option<WarpObservation>; 9] = Default::default();
    if observations.len() > slots.len() {
        return Err(DeriveFailure("warp.observation_capacity"));
    }
    for obs in observations {
        if !(0.0..=1.0).contains(&obs.x)
            || !(0.0..=1.0).contains(&obs.y)
            || !(0.0..=1.0).contains(&obs.confidence)
        {
            return Err(DeriveFailure("warp.invalid_observation"));
        }
        let slot = slots
            .get_mut(obs.part as usize)
            .ok_or(DeriveFailure("warp.invalid_observation"))?;
        if slot.replace(*obs).is_some() {
            return Err(DeriveFailure("warp.ambiguous_observation"));
        }
    }
    let usable = |part: u32, gate| {
        slots[part as usize]
            .filter(|obs| obs.confidence >= gate)
            .map(|o| Point::new(o.x * f64::from(source.0), (1.0 - o.y) * f64::from(source.1)))
    };
    let face = |part| usable(part, FACE_CONFIDENCE_GATE);
    let mut object = WarpObject::neutral();
    if let (Some(left), Some(right)) = (face(P_LEFT_EYE), face(P_RIGHT_EYE)) {
        let axis = unit_axis(left, right);
        let eye_span = (left.x - right.x).hypot(left.y - right.y);
        if let Some(axis) = axis {
            let eye_center = middle(left, right);
            for (feature, center, scale) in [
                (WarpFeature::EyeSize, Some(eye_center), 1.0),
                (WarpFeature::NoseWidth, face(P_NOSE), 1.0),
                (WarpFeature::MouthWidth, face(P_LIPS), 1.0),
                (WarpFeature::JawWidth, face(P_JAW), 1.2),
            ] {
                if let Some(center) = center {
                    object.anchors.push(WarpAnchor {
                        feature,
                        center,
                        axis,
                        inner: eye_span * 0.9 * scale,
                        outer: eye_span * 1.8 * scale,
                    });
                }
            }
        }
    }
    if let (Some(ls), Some(rs), Some(lh), Some(rh)) = (
        face(P_LEFT_SHOULDER),
        face(P_RIGHT_SHOULDER),
        usable(P_LEFT_HIP, HIP_CONFIDENCE_GATE),
        usable(P_RIGHT_HIP, HIP_CONFIDENCE_GATE),
    ) && let Some(axis) = unit_axis(ls, rs)
    {
        let shoulder_span = (rs.x - ls.x).hypot(rs.y - ls.y);
        let hip_span = (rh.x - lh.x).hypot(rh.y - lh.y);
        let shoulders = middle(ls, rs);
        let hips = middle(lh, rh);
        if hip_span >= 1.0 && hips.y > shoulders.y {
            object.anchors.push(WarpAnchor {
                feature: WarpFeature::WaistWidth,
                center: middle(shoulders, hips),
                axis,
                inner: hip_span * 0.5,
                outer: hip_span.max(shoulder_span) * 0.9,
            });
        }
    }
    if object.anchors.is_empty() {
        return Err(DeriveFailure("warp.no_credible_parts"));
    }
    object
        .compile()
        .map_err(|_| DeriveFailure("warp.invalid_object"))?;
    Ok(object)
}

fn middle(a: Point, b: Point) -> Point {
    Point::new(f64::midpoint(a.x, b.x), f64::midpoint(a.y, b.y))
}

fn unit_axis(from: Point, to: Point) -> Option<[f64; 2]> {
    let dx = to.x - from.x;
    let dy = to.y - from.y;
    let length = dx.hypot(dy);
    (length >= 1.0).then_some([dx / length, dy / length])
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
        assert_eq!(object.anchors.len(), lumicraft_core::WARP_FEATURE_COUNT);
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
    fn partial_groups_do_not_block_each_other() {
        let mut face = synthetic_front_observations();
        face[P_LEFT_HIP as usize].confidence = 0.05;
        let object = derive_anchors(&face, (1000, 1000)).unwrap();
        assert_eq!(object.anchors.len(), 4);
        assert!(
            object
                .anchors
                .iter()
                .all(|a| a.feature != WarpFeature::WaistWidth)
        );
        face.retain(|o| o.part > P_JAW);
        assert_eq!(
            derive_anchors(&face, (1000, 1000)).unwrap_err(),
            DeriveFailure("warp.no_credible_parts")
        );
        face.iter_mut()
            .find(|o| o.part == P_LEFT_HIP)
            .unwrap()
            .confidence = 0.6;
        let waist = derive_anchors(&face, (1000, 1000)).unwrap();
        assert_eq!(waist.anchors.len(), 1);
        assert_eq!(waist.anchors[0].feature, WarpFeature::WaistWidth);
    }

    #[test]
    fn ambiguous_malformed_and_truncated_observation_sets_do_not_make_candidates() {
        let mut obs = synthetic_front_observations();
        obs[2].x = 1.000_01;
        assert_eq!(
            derive_anchors(&obs, (1000, 1000)).unwrap_err(),
            DeriveFailure("warp.invalid_observation")
        );
        let mut obs = synthetic_front_observations();
        let duplicate = obs[2];
        obs.pop();
        obs.push(duplicate);
        assert_eq!(
            derive_anchors(&obs, (1000, 1000)).unwrap_err(),
            DeriveFailure("warp.ambiguous_observation")
        );
        obs.push(duplicate);
        assert_eq!(
            derive_anchors(&obs, (1000, 1000)).unwrap_err(),
            DeriveFailure("warp.observation_capacity")
        );
    }
}
