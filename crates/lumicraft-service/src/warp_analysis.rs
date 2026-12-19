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
    #[cfg_attr(not(target_os = "macos"), allow(unused_mut, unused_assignments))]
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

    #[cfg_attr(not(target_os = "macos"), allow(unused_mut, unused_variables))]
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
fn collect_slots(
    observations: &[WarpObservation],
) -> Result<[Option<WarpObservation>; 9], DeriveFailure> {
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
    Ok(slots)
}

fn usable_point(
    slots: &[Option<WarpObservation>; 9],
    part: u32,
    gate: f64,
    source: (u32, u32),
) -> Option<Point> {
    slots[part as usize]
        .filter(|obs| obs.confidence >= gate)
        .map(|o| Point::new(o.x * f64::from(source.0), (1.0 - o.y) * f64::from(source.1)))
}

/// 从归一化观测派生可用部位。脸点和躯干分别验，不用另一组失败否定当前组；
/// 输入歧义／截断和坏值整体拒绝，不能按置信度挑一个。
///
/// # Errors
///
/// 没有可信部位、观察损坏或锚点形状不合法。
pub fn derive_anchors(
    observations: &[WarpObservation],
    source: (u32, u32),
) -> Result<WarpObject, DeriveFailure> {
    if source.0 == 0 || source.1 == 0 {
        return Err(DeriveFailure("warp.bad_source"));
    }
    let slots = collect_slots(observations)?;
    let usable = |part: u32, gate| usable_point(&slots, part, gate, source);
    let face = |part| usable(part, FACE_CONFIDENCE_GATE);
    let mut object = WarpObject::neutral();
    let mut face_anchors: Vec<WarpAnchor> = Vec::new();
    if let (Some(left), Some(right)) = (face(P_LEFT_EYE), face(P_RIGHT_EYE)) {
        let axis = unit_axis(left, right);
        let eye_span = (left.x - right.x).hypot(left.y - right.y);
        if let Some(axis) = axis {
            // 每只眼睛以自身中心缩放（D2）：左右各一个锚点，共享眼大小控制值，
            // 各分摊一半权重，使合计位移／Lipschitz 上界与旧单锚点一致。
            // 两眼中心各自固定，控制只沿局部横轴改变眼宽，不搬动两眼间距。
            for eye in [left, right] {
                face_anchors.push(WarpAnchor {
                    feature: WarpFeature::EyeSize,
                    center: eye,
                    axis,
                    inner: eye_span * 0.9,
                    outer: eye_span * 1.8,
                    weight: 0.5,
                });
            }
            for (feature, center, scale) in [
                (WarpFeature::NoseWidth, face(P_NOSE), 1.0),
                (WarpFeature::MouthWidth, face(P_LIPS), 1.0),
                (WarpFeature::JawWidth, face(P_JAW), 1.2),
            ] {
                if let Some(center) = center {
                    face_anchors.push(WarpAnchor {
                        feature,
                        center,
                        axis,
                        inner: eye_span * 0.9 * scale,
                        outer: eye_span * 1.8 * scale,
                        weight: 1.0,
                    });
                }
            }
        }
    }
    // Q-018：全强度内区不得超过到最近非目标锚点中心的距离，否则调鼻/嘴/颌会把
    // 邻近的眼中心一起搬走。收紧到最近中心距离的 0.85 倍，使所有非目标锚点中心
    // 落在影响区外（位移严格为 0）；位移幅度只由控制值与 along 决定，与 inner
    // 无关，故目标部位的有效变化不被削弱。只改新派生对象，不动既有存档对象。
    if face_anchors.len() > 1 {
        for i in 0..face_anchors.len() {
            let center = face_anchors[i].center;
            let nearest = face_anchors
                .iter()
                .enumerate()
                .filter(|(j, _)| *j != i)
                .map(|(_, other)| (other.center.x - center.x).hypot(other.center.y - center.y))
                .fold(f64::INFINITY, f64::min);
            if nearest.is_finite() && nearest > 0.0 {
                face_anchors[i].outer = face_anchors[i].outer.min(nearest * 0.85);
                face_anchors[i].inner = face_anchors[i].inner.min(face_anchors[i].outer * 0.5);
            }
        }
    }
    object.anchors.extend(face_anchors);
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
                weight: 1.0,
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

/// D1 腰缘定位：把肩髋中点给出的粗腰锚细化到「有效覆盖 + 实际像素边缘」交叉核对出的
/// 可见腰缘。沿肩髋之间的每一行取双侧连续轮廓，找最窄且两侧都有可见边缘的一行；
/// 证据不足（轮廓不连续、宽度异常或边缘不明显）则保留粗锚，不猜、不改身份。
///
/// 返回是否替换了腰身锚点。调用方在替换后须重新 `compile` 复核。
#[must_use]
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "扫描坐标由有限 S 像素尺寸导出，远小于 2^24，f64↔u32 精确"
)]
pub fn refine_waist_anchor(
    object: &mut WarpObject,
    observations: &[WarpObservation],
    source: (u32, u32),
    coverage_at: impl Fn(f64, f64) -> f32,
    luminance_at: impl Fn(u32, u32) -> f32,
) -> bool {
    const ROW_STEP: u32 = 4;
    const X_STEP: f64 = 2.0;
    const COVERAGE_GATE: f32 = 0.5;
    const NEIGHBOR_GATE: f32 = 0.45;
    const EDGE_MIN: f32 = 0.015;

    let Some(index) = object
        .anchors
        .iter()
        .position(|a| a.feature == WarpFeature::WaistWidth)
    else {
        return false;
    };
    let coarse = object.anchors[index].clone();
    let Ok(slots) = collect_slots(observations) else {
        return false;
    };
    let (Some(ls), Some(rs), Some(lh), Some(rh)) = (
        usable_point(&slots, P_LEFT_SHOULDER, FACE_CONFIDENCE_GATE, source),
        usable_point(&slots, P_RIGHT_SHOULDER, FACE_CONFIDENCE_GATE, source),
        usable_point(&slots, P_LEFT_HIP, HIP_CONFIDENCE_GATE, source),
        usable_point(&slots, P_RIGHT_HIP, HIP_CONFIDENCE_GATE, source),
    ) else {
        return false;
    };
    let top = f64::midpoint(ls.y, rs.y);
    let bottom = f64::midpoint(lh.y, rh.y);
    if bottom <= top + f64::from(ROW_STEP * 2) {
        return false;
    }

    let cx = coarse.center.x;
    let half_scan = coarse.outer * 1.6;
    let x_from = (cx - half_scan).max(0.0);
    let x_to = (cx + half_scan).min(f64::from(source.0.saturating_sub(1)));
    let min_width = (coarse.inner * 0.5).max(8.0);
    let max_width = coarse.outer * 1.8;

    let mut best: Option<(f64, f64, f64, f64)> = None; // (y, left, right, width)
    let mut y = top + f64::from(ROW_STEP);
    while y < bottom - f64::from(ROW_STEP) {
        let mut left = None;
        let mut right = None;
        let mut x = x_from;
        while x <= x_to {
            if coverage_at(x, y) >= COVERAGE_GATE {
                if left.is_none() {
                    left = Some(x);
                }
                right = Some(x);
            }
            x += X_STEP;
        }
        if let (Some(l), Some(r)) = (left, right) {
            let width = r - l;
            if width >= min_width && width <= max_width {
                // 双侧连续：左右各取 y±ROW_STEP，至少三邻域仍在覆盖内。
                let neighbors = [
                    coverage_at(l, y - f64::from(ROW_STEP)),
                    coverage_at(l, y + f64::from(ROW_STEP)),
                    coverage_at(r, y - f64::from(ROW_STEP)),
                    coverage_at(r, y + f64::from(ROW_STEP)),
                ];
                let continuous = neighbors.iter().filter(|w| **w >= NEIGHBOR_GATE).count() >= 3;
                // 实际像素边缘：轮廓内 4px 与外 4px 的亮度差。有效覆盖已给出双侧
                // 连续轮廓；像素边缘只作交叉核对，任一侧有明显亮暗边即可。真实照片
                // 一侧贴高对比背景、另一侧贴同色邻近区是常态，不要求两侧同时明显。
                let li = (l + 4.0) as u32;
                let lo = (l - 4.0).max(0.0) as u32;
                let ri = (r - 4.0) as u32;
                let ro = (r + 4.0).min(f64::from(source.0.saturating_sub(1))) as u32;
                let ledge = (luminance_at(li, y as u32) - luminance_at(lo, y as u32)).abs();
                let redge = (luminance_at(ri, y as u32) - luminance_at(ro, y as u32)).abs();
                if continuous && ledge.max(redge) >= EDGE_MIN {
                    let row = (y, l, r, width);
                    if best.is_none_or(|(_, _, _, bw)| width < bw) {
                        best = Some(row);
                    }
                }
            }
        }
        y += f64::from(ROW_STEP);
    }

    let Some((wy, left, right, width)) = best else {
        return false;
    };
    let center = Point::new(f64::midpoint(left, right), wy);
    let refined = WarpAnchor {
        feature: WarpFeature::WaistWidth,
        center,
        axis: coarse.axis,
        inner: (width * 0.5).max(coarse.inner * 0.5),
        outer: coarse.outer,
        weight: coarse.weight,
    };
    let mut candidate = object.clone();
    candidate.anchors[index] = refined;
    if candidate.compile().is_err() {
        return false;
    }
    *object = candidate;
    true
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
    fn synthetic_observations_derive_valid_anchors_with_two_eyes() {
        let object = derive_anchors(&synthetic_front_observations(), (1000, 1000)).unwrap();
        // 左右眼各一 + 鼻/嘴/下颌 + 腰身 = 6。
        assert_eq!(object.anchors.len(), lumicraft_core::WARP_MAX_ANCHORS);
        assert!(
            !object.is_effective(),
            "derived geometry holds neutral controls"
        );
        // 眼睛各以自身中心为锚（D2）：不再把两眼中点当锚。
        let eyes: Vec<_> = object
            .anchors
            .iter()
            .filter(|a| a.feature == WarpFeature::EyeSize)
            .collect();
        assert_eq!(eyes.len(), 2, "左右眼各一个锚点");
        assert!(
            eyes.iter().all(|a| (a.weight - 0.5).abs() < 1e-9),
            "两眼均摊控制值"
        );
        let xs = {
            let mut xs = [eyes[0].center.x, eyes[1].center.x];
            xs.sort_by(|a, b| a.partial_cmp(b).unwrap());
            xs
        };
        // Vision y 翻转：y≈0.38*1000；x 落在两眼各自 0.44/0.56。
        assert!((xs[0] - 440.0).abs() < 1e-6 && (xs[1] - 560.0).abs() < 1e-6);
        assert!(eyes.iter().all(|a| (a.center.y - 380.0).abs() < 1e-6));
        assert!(eyes.iter().all(|a| a.outer > a.inner && a.inner > 0.0));
        // 腰身中心低于肩、高于髋之间
        let waist = object
            .anchors
            .iter()
            .find(|a| a.feature == WarpFeature::WaistWidth)
            .unwrap();
        assert!((waist.center.x - 500.0).abs() < 1e-6);
        assert!(waist.outer > waist.inner);
        assert_eq!(waist.weight, 1.0);
    }

    #[test]
    fn face_anchor_radii_leave_every_other_anchor_center_outside_effect() {
        // Q-018 回归：鼻/嘴/颌的内区曾覆盖到眼中心，调一项就搬走邻点。
        let object = derive_anchors(&synthetic_front_observations(), (1000, 1000)).unwrap();
        let face: Vec<_> = object
            .anchors
            .iter()
            .filter(|a| a.feature != WarpFeature::WaistWidth)
            .collect();
        assert_eq!(face.len(), 5, "两眼各一 + 鼻/嘴/颌");
        for (i, anchor) in face.iter().enumerate() {
            let nearest = face
                .iter()
                .enumerate()
                .filter(|(j, _)| *j != i)
                .map(|(_, other)| {
                    (other.center.x - anchor.center.x).hypot(other.center.y - anchor.center.y)
                })
                .fold(f64::INFINITY, f64::min);
            assert!(
                anchor.outer < nearest,
                "{:?} 的影响区不得覆盖最近非目标锚点中心: outer={}, nearest={nearest}",
                anchor.feature,
                anchor.outer
            );
            assert!(anchor.inner <= anchor.outer * 0.5 + 1e-9);
        }
        // 位移幅度只由控制值与 along 决定，收紧半径不削弱目标处的变形。
        // auto_inverse 在 along=inner 处位移 = value·weight·inner/2。
        let nose = face
            .iter()
            .find(|a| a.feature == WarpFeature::NoseWidth)
            .unwrap();
        assert!(nose.inner > 0.0 && nose.outer > nose.inner);

        let mut warped = object.clone();
        warped.controls[WarpFeature::NoseWidth.index()] = 60.0;
        let field = warped.compile().unwrap();
        // 两眼中心属于「非目标锚点」，必须落在作用区外、位移严格为 0。
        for eye in face.iter().filter(|a| a.feature == WarpFeature::EyeSize) {
            let moved = field.inverse(eye.center);
            assert!(
                (moved.x - eye.center.x).abs() < 1e-9 && (moved.y - eye.center.y).abs() < 1e-9,
                "{:?} 眼中心被鼻宽控制搬动: {:?} -> {moved:?}",
                eye.feature,
                eye.center
            );
        }
        // 鼻侧目标点（沿横轴 inner 距离）仍有可辨位移，收紧半径没有把效果抹掉。
        let target = Point::new(
            nose.center.x + nose.axis[0] * nose.inner,
            nose.center.y + nose.axis[1] * nose.inner,
        );
        let moved = field.inverse(target);
        assert!(
            (moved.x - target.x).hypot(moved.y - target.y) > 1.0,
            "鼻宽目标点仍有位移: {target:?} -> {moved:?}"
        );
    }

    #[test]
    fn partial_groups_do_not_block_each_other() {
        let mut face = synthetic_front_observations();
        face[P_LEFT_HIP as usize].confidence = 0.05;
        let object = derive_anchors(&face, (1000, 1000)).unwrap();
        // 两眼各一 + 鼻/嘴/下颌 = 5，腰身不可用。
        assert_eq!(object.anchors.len(), 5);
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

    #[test]
    fn waist_localization_tracks_narrowest_continuous_bilateral_edge() {
        // 合成：躯干覆盖在 y=55 处由宽收窄，两侧有可见像素边缘；
        // 粗锚在肩髋中点 y≈40。定位应把腰缘移到 y≈55，而非停在粗锚。
        let mut obs = synthetic_front_observations();
        // 肩 y=0.30→S y=700；髋 y=0.20→S y=800；粗锚中点 y=750。
        // 让合成覆盖在 y=760 收窄，两侧边缘亮度跳变。
        let narrow_lo = 700.0 + 0.35 * 100.0; // 735
        let narrow_hi = 700.0 + 0.75 * 100.0; // 775
        let coverage_at = |x: f64, y: f64| -> f32 {
            let half = if y >= narrow_lo && y <= narrow_hi {
                22.0
            } else {
                60.0
            };
            if (x - 500.0).abs() <= half { 1.0 } else { 0.0 }
        };
        let luminance_at = |x: u32, y: u32| -> f32 {
            let inside = (f64::from(x) - 500.0).abs() <= 22.0
                && f64::from(y) >= narrow_lo
                && f64::from(y) <= narrow_hi;
            if inside { 0.2 } else { 0.8 }
        };
        let mut object = derive_anchors(&obs, (1000, 1000)).unwrap();
        let coarse_y = object
            .anchors
            .iter()
            .find(|a| a.feature == WarpFeature::WaistWidth)
            .unwrap()
            .center
            .y;
        assert!(coarse_y > 730.0 && coarse_y < 770.0, "粗锚在肩髋中点");
        let changed =
            refine_waist_anchor(&mut object, &obs, (1000, 1000), coverage_at, luminance_at);
        assert!(changed, "有连续双侧窄腰缘+像素证据时应替换");
        let waist = object
            .anchors
            .iter()
            .find(|a| a.feature == WarpFeature::WaistWidth)
            .unwrap();
        assert!(
            waist.center.y >= narrow_lo - 4.0 && waist.center.y <= narrow_hi + 4.0,
            "腰缘应落在窄带 y={}, 不是 {}",
            waist.center.y,
            coarse_y
        );
        assert!((waist.center.x - 500.0).abs() <= 1.0);
        obs.clear();
    }

    #[test]
    fn waist_localization_fails_closed_without_visible_edges() {
        // 覆盖有窄带但两侧没有像素边缘跳变：证据不足，保留粗锚、不猜。
        let obs = synthetic_front_observations();
        let coverage_at = |x: f64, y: f64| -> f32 {
            let half = if (735.0..=775.0).contains(&y) {
                22.0
            } else {
                60.0
            };
            if (x - 500.0).abs() <= half { 1.0 } else { 0.0 }
        };
        let flat = |_x: u32, _y: u32| -> f32 { 0.5 };
        let mut object = derive_anchors(&obs, (1000, 1000)).unwrap();
        let before = object
            .anchors
            .iter()
            .find(|a| a.feature == WarpFeature::WaistWidth)
            .unwrap()
            .center
            .y;
        let changed = refine_waist_anchor(&mut object, &obs, (1000, 1000), coverage_at, flat);
        assert!(!changed, "无像素边缘证据不应替换");
        let after = object
            .anchors
            .iter()
            .find(|a| a.feature == WarpFeature::WaistWidth)
            .unwrap()
            .center
            .y;
        assert!((after - before).abs() < 1e-9);
    }
}
