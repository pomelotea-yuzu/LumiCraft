//! C17 · 以确认人物为上限的真实离线唇／颊候选与条件确认。
//!
//! 平台侧只取方向已校正的有界代理和 Vision 原始关键点；连续点序→代理边界坐标→S 回投、
//! 硬排除、遮挡正证据与条件事务都在服务侧完成。候选不入档、不进准确帧。

#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::many_single_char_names,
    clippy::too_many_lines,
    clippy::too_many_arguments,
    reason = "代理栅格与 S 坐标都由有界源尺寸钳制；数值换算集中在适配层"
)]

use std::fmt::Debug;
use std::sync::Arc;

use lumicraft_core::{
    ANALYSIS_SPEC_VERSION, AnalysisRequestKey, CoverageMap, CoverageRect, EditDocument,
    MAKEUP_COVERAGE_RESULT_TYPE, MAKEUP_RESULT_VERSION, MakeupBinding, MakeupMaskRef, MakeupParams,
    MakeupPart, MakeupSlot, RenderPlan, RenderTarget,
};

use crate::analysis::AnalysisTicket as SlotTicket;
use crate::budget::{BudgetKind, BudgetLease};
use crate::error::ServiceError;
use crate::person::ProxyImage;
use crate::skin::{FaceRect, Landmark, LandmarkObservation, LandmarkPart, observe_landmarks};
use crate::{EditorService, TaskClass, TaskPriority, lock};

#[derive(Debug, Clone)]
pub struct RawMakeup {
    pub width: u32,
    pub height: u32,
    pub rect: CoverageRect,
    pub lip: Option<Vec<f32>>,
    pub blush: Option<Vec<f32>>,
    pub lip_exclusion: Vec<u8>,
    pub blush_exclusion: Vec<u8>,
    pub lip_available: bool,
    pub blush_available: bool,
    pub lip_reason: String,
    pub blush_reason: String,
}

#[derive(Debug, Default)]
pub(crate) struct MakeupSlotState {
    pub(crate) candidate: Option<MakeupCandidateSet>,
}

#[derive(Debug, Clone)]
pub(crate) struct MakeupCandidateSet {
    pub(crate) ticket: SlotTicket,
    pub(crate) key: AnalysisRequestKey,
    pub(crate) raw: RawMakeup,
    pub(crate) range_id: String,
    pub(crate) person_id: String,
    pub(crate) person_content_id: String,
    pub(crate) _leases: Vec<Arc<BudgetLease>>,
}

/// 平台适配只吃有界代理与唯一确认人物的有效范围；不认识档库或方案。
pub trait MakeupProvider: Send + Sync + Debug {
    fn version(&self) -> String;

    /// 返回零或一个可确认候选；多脸、点溢出、遮挡不可证都拒绝受影响部位。
    ///
    /// # Errors
    /// 平台不可用、人脸归属失败、多脸或关键点不完整。
    fn analyze(&self, proxy: &ProxyImage, person: &CoverageMap) -> Result<RawMakeup, ServiceError>;
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct VisionMakeupProvider;

impl VisionMakeupProvider {
    pub(crate) fn version() -> String {
        format!("{}-interpretation.1", crate::skin::vision_version())
    }
}

impl MakeupProvider for VisionMakeupProvider {
    fn version(&self) -> String {
        Self::version()
    }

    fn analyze(&self, proxy: &ProxyImage, person: &CoverageMap) -> Result<RawMakeup, ServiceError> {
        let observed = observe_landmarks(proxy)?;
        derive_makeup(proxy, person, &observed)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Point {
    x: f64,
    y: f64,
}

fn point_pixel(point: &Landmark, face: &FaceRect, proxy: (u32, u32)) -> Point {
    Point {
        x: (f64::from(face.x) + f64::from(point.x) * f64::from(face.width)) * f64::from(proxy.0),
        y: (1.0 - (f64::from(face.y) + f64::from(point.y) * f64::from(face.height)))
            * f64::from(proxy.1),
    }
}

fn region_at(
    observation: &LandmarkObservation,
    part: LandmarkPart,
    proxy: (u32, u32),
) -> Vec<Point> {
    observation
        .face
        .points
        .iter()
        .filter(|p| p.part == part)
        .map(|p| point_pixel(p, &observation.face.rect, proxy))
        .collect()
}

fn centroid(points: &[Point]) -> Option<Point> {
    if points.is_empty() {
        return None;
    }
    let n = points.len() as f64;
    Some(Point {
        x: points.iter().map(|p| p.x).sum::<f64>() / n,
        y: points.iter().map(|p| p.y).sum::<f64>() / n,
    })
}

fn polygon_area(points: &[Point]) -> f64 {
    let mut sum = 0.0;
    for (index, point) in points.iter().enumerate() {
        let next = points[(index + 1) % points.len()];
        sum += point.x * next.y - next.x * point.y;
    }
    (sum * 0.5).abs()
}

fn inside_polygon(point: Point, polygon: &[Point]) -> bool {
    let mut inside = false;
    for (index, p) in polygon.iter().enumerate() {
        let q = polygon[(index + 1) % polygon.len()];
        if (p.y > point.y) != (q.y > point.y)
            && point.x < (q.x - p.x) * (point.y - p.y) / (q.y - p.y) + p.x
        {
            inside = !inside;
        }
    }
    inside
}

fn distance_to_polygon(point: Point, polygon: &[Point]) -> f64 {
    let mut best = f64::INFINITY;
    for (index, p) in polygon.iter().enumerate() {
        let q = polygon[(index + 1) % polygon.len()];
        let dx = q.x - p.x;
        let dy = q.y - p.y;
        let length2 = dx * dx + dy * dy;
        let t = if length2 > 0.0 {
            (((point.x - p.x) * dx + (point.y - p.y) * dy) / length2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        best = best.min((point.x - p.x - t * dx).hypot(point.y - p.y - t * dy));
    }
    best
}

#[allow(clippy::cast_precision_loss, reason = "8-bit 代理在 f64 中精确")]
fn color_at(proxy: &ProxyImage, x: u32, y: u32) -> [f64; 3] {
    let at = ((y as usize) * (proxy.width as usize) + x as usize) * 4;
    [
        f64::from(proxy.rgba[at]),
        f64::from(proxy.rgba[at + 1]),
        f64::from(proxy.rgba[at + 2]),
    ]
}

fn color_distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    let sum_a = (a[0] + a[1] + a[2]).max(1.0);
    let sum_b = (b[0] + b[1] + b[2]).max(1.0);
    let ar = a[0] / sum_a;
    let ab = a[2] / sum_a;
    let br = b[0] / sum_b;
    let bb = b[2] / sum_b;
    let ay = (0.2126 * a[0] + 0.7152 * a[1] + 0.0722 * a[2]) / 255.0;
    let by = (0.2126 * b[0] + 0.7152 * b[1] + 0.0722 * b[2]) / 255.0;
    let cr = (ar - br) * 2.4;
    let cb = (ab - bb) * 2.4;
    let cy = ay - by;
    (cr * cr + cb * cb + cy * cy * 0.6).sqrt()
}

fn edge_at(proxy: &ProxyImage, x: u32, y: u32) -> f64 {
    if x == 0 || y == 0 || x + 1 >= proxy.width || y + 1 >= proxy.height {
        return 0.0;
    }
    let lum = |xx: u32, yy: u32| {
        let c = color_at(proxy, xx, yy);
        (0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]) / 255.0
    };
    (lum(x + 1, y) - lum(x - 1, y)).hypot(lum(x, y + 1) - lum(x, y - 1))
}

fn mark(exclusion: &mut [u8], x: u32, y: u32, margin: u32, w: u32, h: u32) {
    for yy in y.saturating_sub(margin)..=(y + margin).min(h - 1) {
        for xx in x.saturating_sub(margin)..=(x + margin).min(w - 1) {
            exclusion[yy as usize * w as usize + xx as usize] = 1;
        }
    }
}

/// 从可见颊部锚点向目标核心的连通性正证据；不靠肤色相似或有地标直接放行。
fn cheek_connected(
    proxy: &ProxyImage,
    person_weight: &impl Fn(u32, u32) -> f32,
    core: &[(u32, u32)],
    anchor: Point,
    seed: [f64; 3],
) -> bool {
    if core.is_empty() {
        return false;
    }
    let (w, h) = (proxy.width, proxy.height);
    let start = (anchor.x.max(0.0) as u32).min(w - 1);
    let start_y = (anchor.y.max(0.0) as u32).min(h - 1);
    let mut visited = vec![0u8; (w * h) as usize];
    let mut queue = std::collections::VecDeque::new();
    let at = start_y as usize * w as usize + start as usize;
    visited[at] = 1;
    queue.push_back((start, start_y));
    while let Some((x, y)) = queue.pop_front() {
        let color = color_at(proxy, x, y);
        if color_distance(color, seed) > 0.24 || edge_at(proxy, x, y) > 0.22 {
            continue;
        }
        for (nx, ny) in [
            (x.saturating_sub(1), y),
            (x + 1, y),
            (x, y.saturating_sub(1)),
            (x, y + 1),
        ] {
            if nx >= w || ny >= h {
                continue;
            }
            let next = ny as usize * w as usize + nx as usize;
            if visited[next] != 0 {
                continue;
            }
            visited[next] = 1;
            if person_weight(nx, ny) >= 0.6 && edge_at(proxy, nx, ny) <= 0.22 {
                queue.push_back((nx, ny));
            }
        }
    }
    let reached = core
        .iter()
        .filter(|(x, y)| visited[*y as usize * w as usize + *x as usize] != 0)
        .count();
    reached * 2 >= core.len()
}

fn lip_candidate(
    proxy: &ProxyImage,
    observed: &LandmarkObservation,
    exclusion: &mut [u8],
    w: u32,
    h: u32,
) -> Option<Vec<f32>> {
    if observed.overflow || observed.truncated_faces {
        return None;
    }
    let outer = region_at(
        observed,
        LandmarkPart::OuterLips,
        (proxy.width, proxy.height),
    );
    let inner = region_at(
        observed,
        LandmarkPart::InnerLips,
        (proxy.width, proxy.height),
    );
    if outer.len() < 10 || inner.len() < 4 {
        return None;
    }
    let outer_area = polygon_area(&outer);
    let inner_area = polygon_area(&inner);
    if outer_area < 8.0 || inner_area > outer_area * 0.45 {
        return None; // 张口或轮廓折叠：不能辨开唇缘与口腔
    }
    let face_w = f64::from(observed.face.rect.width) * f64::from(proxy.width);
    let face_h = f64::from(observed.face.rect.height) * f64::from(proxy.height);
    let feather = (face_w.min(face_h) * 0.018).max(1.5);
    let x0 = (outer.iter().map(|p| p.x).fold(f64::INFINITY, f64::min) - feather).max(0.0) as u32;
    let y0 = (outer.iter().map(|p| p.y).fold(f64::INFINITY, f64::min) - feather).max(0.0) as u32;
    let x1 = (outer.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max) + feather)
        .min(f64::from(w - 1)) as u32;
    let y1 = (outer.iter().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max) + feather)
        .min(f64::from(h - 1)) as u32;
    let mut samples = vec![0.0f32; (w * h) as usize];
    let mut core = 0usize;
    for y in y0..=y1 {
        for x in x0..=x1 {
            let point = Point {
                x: f64::from(x) + 0.5,
                y: f64::from(y) + 0.5,
            };
            let at = y as usize * w as usize + x as usize;
            if !inside_polygon(point, &outer) {
                exclusion[at] = 1;
                continue;
            }
            let d_outer = distance_to_polygon(point, &outer);
            let mut value = (d_outer / feather).clamp(0.0, 1.0);
            if inside_polygon(point, &inner) {
                let d_inner = distance_to_polygon(point, &inner);
                value *= (d_inner / feather).clamp(0.0, 1.0);
                exclusion[at] = 1;
            }
            samples[at] = value as f32;
            if value >= 0.75 {
                core += 1;
            }
        }
    }
    for point in inner.iter().chain(outer.iter()) {
        mark(
            exclusion,
            point.x.max(0.0) as u32,
            point.y.max(0.0) as u32,
            1,
            w,
            h,
        );
    }
    // 唇内高梯度／异色占比过高说明唇缘与遮挡物（手、吸管、杯沿）不可可靠分开。
    let lip_seed = color_at(
        proxy,
        centroid(&outer).map_or(0.0, |p| p.x).max(0.0) as u32,
        centroid(&outer).map_or(0.0, |p| p.y).max(0.0) as u32,
    );
    let mut counted = 0usize;
    let mut occluded = 0usize;
    for y in y0..=y1 {
        for x in x0..=x1 {
            let at = y as usize * w as usize + x as usize;
            if samples[at] <= 0.0 {
                continue;
            }
            counted += 1;
            if edge_at(proxy, x, y) > 0.30 || color_distance(color_at(proxy, x, y), lip_seed) > 0.46
            {
                occluded += 1;
            }
        }
    }
    let reliable = counted == 0 || occluded * 3 < counted;
    (core >= 12 && reliable).then_some(samples)
}

fn blush_candidate(
    proxy: &ProxyImage,
    person_weight: &impl Fn(u32, u32) -> f32,
    observed: &LandmarkObservation,
    exclusion: &mut [u8],
    w: u32,
    h: u32,
) -> Option<(Vec<f32>, bool)> {
    if observed.overflow || observed.truncated_faces {
        return None;
    }
    let outer = region_at(
        observed,
        LandmarkPart::OuterLips,
        (proxy.width, proxy.height),
    );
    let contour = region_at(
        observed,
        LandmarkPart::FaceContour,
        (proxy.width, proxy.height),
    );
    let eyes = [
        region_at(observed, LandmarkPart::LeftEye, (proxy.width, proxy.height)),
        region_at(
            observed,
            LandmarkPart::RightEye,
            (proxy.width, proxy.height),
        ),
    ];
    let brows = region_at(
        observed,
        LandmarkPart::LeftEyebrow,
        (proxy.width, proxy.height),
    )
    .into_iter()
    .chain(region_at(
        observed,
        LandmarkPart::RightEyebrow,
        (proxy.width, proxy.height),
    ))
    .collect::<Vec<_>>();
    let nose = region_at(observed, LandmarkPart::Nose, (proxy.width, proxy.height));
    let (Some(mouth), Some(nose_center)) = (centroid(&outer), centroid(&nose)) else {
        return None;
    };
    if outer.len() < 10 || contour.len() < 12 || nose.len() < 4 {
        return None;
    }
    let face_w = f64::from(observed.face.rect.width) * f64::from(proxy.width);
    let face_h = f64::from(observed.face.rect.height) * f64::from(proxy.height);
    let mut samples = vec![0.0f32; (w * h) as usize];
    let mut accepted = 0usize;
    for eye in &eyes {
        let Some(eye_center) = centroid(eye) else {
            continue;
        };
        let side = if eye_center.x >= nose_center.x {
            1.0
        } else {
            -1.0
        };
        let extreme = contour
            .iter()
            .filter(|p| (p.x - nose_center.x) * side > 0.0)
            .map(|p| p.x)
            .fold(f64::NEG_INFINITY, f64::max);
        if !extreme.is_finite() {
            continue;
        }
        // 侧面时可见颊部在眼与嘴之间，不是眼到脸廓外缘；只做小幅外移，
        // 否则半脸特写会把覆盖投到发际或耳朵上。
        let cx = eye_center.x * 0.55 + mouth.x * 0.45 + side * face_w * 0.06;
        let cy = eye_center.y * 0.55 + mouth.y * 0.45 + face_h * 0.02;
        let _ = extreme;
        let rx = face_w * 0.19;
        let ry = face_h * 0.20;
        let center = Point { x: cx, y: cy };
        if !inside_polygon(center, &contour)
            || distance_to_polygon(center, &contour) < rx.min(ry) * 0.25
        {
            continue;
        }
        let y0 = (cy - ry * 0.6).max(0.0) as u32;
        let y1 = ((cy + ry * 0.6).min(f64::from(h - 1))) as u32;
        let x0 = (cx - rx * 0.6).max(0.0) as u32;
        let x1 = ((cx + rx * 0.6).min(f64::from(w - 1))) as u32;
        let core: Vec<(u32, u32)> = (y0..=y1.max(y0))
            .flat_map(move |y| (x0..=x1.max(x0)).map(move |x| (x, y)))
            .filter(|(x, y)| {
                let q = ((f64::from(*x) + 0.5 - cx) / (rx * 0.6)).powi(2)
                    + ((f64::from(*y) + 0.5 - cy) / (ry * 0.6)).powi(2);
                q <= 1.0
            })
            .collect();
        let anchor = Point {
            x: cx.clamp(0.0, f64::from(w - 1)),
            y: cy.clamp(0.0, f64::from(h - 1)),
        };
        let seed = color_at(proxy, anchor.x.max(0.0) as u32, anchor.y.max(0.0) as u32);
        if !cheek_connected(proxy, person_weight, &core, anchor, seed) {
            continue;
        }
        let mut side_samples = vec![0.0f32; (w * h) as usize];
        let x0 = (cx - rx).max(0.0) as u32;
        let x1 = (cx + rx).min(f64::from(w - 1)) as u32;
        let y0 = (cy - ry).max(0.0) as u32;
        let y1 = (cy + ry).min(f64::from(h - 1)) as u32;
        for y in y0..=y1 {
            for x in x0..=x1 {
                let q = ((f64::from(x) + 0.5 - cx) / rx).powi(2)
                    + ((f64::from(y) + 0.5 - cy) / ry).powi(2);
                if q >= 1.0 {
                    continue;
                }
                let at = y as usize * w as usize + x as usize;
                if person_weight(x, y) < 0.6 || edge_at(proxy, x, y) > 0.22 {
                    exclusion[at] = 1;
                    continue;
                }
                if color_distance(color_at(proxy, x, y), seed) > 0.28 {
                    exclusion[at] = 1; // 发丝、饰物等遮挡边界不镜像补出
                    continue;
                }
                side_samples[at] = ((1.0 - q) as f32).powf(1.5);
            }
        }
        for (index, value) in side_samples.iter().enumerate() {
            samples[index] = samples[index].max(*value);
        }
        accepted += 1;
    }
    // 硬保护：眼眉、鼻、唇与发际共享一套排除，任何插值邻点都不能越入。
    for part in [
        LandmarkPart::LeftEye,
        LandmarkPart::RightEye,
        LandmarkPart::LeftEyebrow,
        LandmarkPart::RightEyebrow,
        LandmarkPart::Nose,
        LandmarkPart::NoseCrest,
    ] {
        for point in region_at(observed, part, (proxy.width, proxy.height)) {
            let margin = (face_w * 0.045).round().max(1.0) as u32;
            mark(
                exclusion,
                point.x.max(0.0) as u32,
                point.y.max(0.0) as u32,
                margin,
                w,
                h,
            );
        }
    }
    for point in &outer {
        mark(
            exclusion,
            point.x.max(0.0) as u32,
            point.y.max(0.0) as u32,
            2,
            w,
            h,
        );
    }
    for point in &brows {
        mark(
            exclusion,
            point.x.max(0.0) as u32,
            point.y.max(0.0) as u32,
            1,
            w,
            h,
        );
    }
    (accepted > 0).then_some((samples, accepted > 1))
}

/// 按拟采用的正式策略从真实代理生成候选；点溢出/缺部位/遮挡都 fail closed。
pub(crate) fn derive_makeup(
    proxy: &ProxyImage,
    person: &CoverageMap,
    observed: &LandmarkObservation,
) -> Result<RawMakeup, ServiceError> {
    let (w, h) = (proxy.width, proxy.height);
    let count = (w as usize).saturating_mul(h as usize);
    if count == 0 || count > 4_000_000 {
        return Err(ServiceError::Fault("makeup.proxy_size"));
    }
    let face = &observed.face.rect;
    let pad_x = (f64::from(face.width) * 0.35).max(0.01);
    let pad_y = (f64::from(face.height) * 0.35).max(0.01);
    let fx = f64::from(face.x);
    let fy = f64::from(face.y);
    let fw = f64::from(face.width);
    let fh = f64::from(face.height);
    let gx0 = ((fx - pad_x).max(0.0) * f64::from(w)) as u32;
    let gy0 = ((1.0 - (fy + fh + pad_y)).max(0.0) * f64::from(h)) as u32;
    let gx1 = ((fx + fw + pad_x).min(1.0) * f64::from(w))
        .ceil()
        .min(f64::from(w)) as u32;
    let gy1 = ((1.0 - fy + pad_y).min(1.0) * f64::from(h))
        .ceil()
        .min(f64::from(h)) as u32;
    if gx1 <= gx0 || gy1 <= gy0 {
        return Err(ServiceError::Fault("makeup.invalid_rect"));
    }
    let (sw, sh) = person.request().source_size;
    let person_weight = |x: u32, y: u32| -> f32 {
        let sx = (f64::from(x) + 0.5) * f64::from(sw) / f64::from(w) - 0.5;
        let sy = (f64::from(y) + 0.5) * f64::from(sh) / f64::from(h) - 0.5;
        person.weight_at(sx.max(0.0) as f32, sy.max(0.0) as f32)
    };
    let grid_count = (gx1 - gx0) as usize * (gy1 - gy0) as usize;
    let mut lip_exclusion = vec![0u8; grid_count];
    let mut blush_exclusion = vec![0u8; grid_count];
    // 局部数组按代理整幅索引，导出时再裁到 face 网格。
    let mut full_lip_exclusion = vec![0u8; count];
    let mut full_blush_exclusion = vec![0u8; count];
    let lip = lip_candidate(proxy, observed, &mut full_lip_exclusion, w, h);
    let blush = blush_candidate(
        proxy,
        &person_weight,
        observed,
        &mut full_blush_exclusion,
        w,
        h,
    );
    if lip.is_none() && blush.is_none() {
        return Err(ServiceError::Fault("makeup.no_available_part"));
    }
    let crop = |full: &[f32]| -> Vec<f32> {
        let mut out = Vec::with_capacity(grid_count);
        for y in gy0..gy1 {
            for x in gx0..gx1 {
                out.push(full[y as usize * w as usize + x as usize]);
            }
        }
        out
    };
    let crop_exclusion = |full: &mut [u8], out: &mut [u8]| {
        for (row, y) in (gy0..gy1).enumerate() {
            for (col, x) in (gx0..gx1).enumerate() {
                out[row * (gx1 - gx0) as usize + col] = full[y as usize * w as usize + x as usize];
            }
        }
    };
    crop_exclusion(&mut full_lip_exclusion, &mut lip_exclusion);
    crop_exclusion(&mut full_blush_exclusion, &mut blush_exclusion);
    Ok(RawMakeup {
        width: gx1 - gx0,
        height: gy1 - gy0,
        rect: crate::person::map_rect(
            CoverageRect {
                x0: gx0,
                y0: gy0,
                x1: gx1,
                y1: gy1,
            },
            (w, h),
            (sw, sh),
        ),
        lip: lip.as_ref().map(|samples| crop(samples)),
        blush: blush.as_ref().map(|(samples, _)| crop(samples)),
        lip_exclusion,
        blush_exclusion,
        lip_available: lip.is_some(),
        blush_available: blush.is_some(),
        lip_reason: if lip.is_some() {
            String::new()
        } else {
            "makeup.lip_unreliable".to_string()
        },
        blush_reason: if blush.is_some() {
            String::new()
        } else {
            "makeup.blush_unreliable".to_string()
        },
    })
}

/// 请求键只含实际显影前缀、方向校正尺寸、有效人物范围与解释版本。
#[must_use]
pub(crate) fn makeup_request_key(
    person: &AnalysisRequestKey,
    provider_version: &str,
    _range_id: &str,
) -> AnalysisRequestKey {
    AnalysisRequestKey {
        source_hex: person.source_hex.clone(),
        develop_key: person.develop_key.clone(),
        source_size: person.source_size,
        result_type: MAKEUP_COVERAGE_RESULT_TYPE.to_string(),
        // 调用方已把有效人物范围身份编进 provider_version；这里不再二次追加。
        provider_version: provider_version.to_string(),
        spec_version: ANALYSIS_SPEC_VERSION,
    }
}

#[must_use]
pub(crate) const fn result_version() -> u32 {
    MAKEUP_RESULT_VERSION
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MakeupCandidateWire {
    pub handle: String,
    pub x0: u32,
    pub y0: u32,
    pub x1: u32,
    pub y1: u32,
    pub parts: Vec<String>,
    pub lip_reason: String,
    pub blush_reason: String,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MakeupDetectionWire {
    pub candidates: Vec<MakeupCandidateWire>,
    pub reason: String,
    pub provider: String,
    pub key: String,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MakeupConfirmWire {
    pub object_id: String,
    pub revision: u64,
    pub document: EditDocument,
}

fn candidate_wire(set: &MakeupCandidateSet) -> MakeupDetectionWire {
    let mut parts = Vec::new();
    if set.raw.lip_available {
        parts.push("lip".to_string());
    }
    if set.raw.blush_available {
        parts.push("blush".to_string());
    }
    MakeupDetectionWire {
        candidates: vec![MakeupCandidateWire {
            handle: "makeup-1".to_string(),
            x0: set.raw.rect.x0,
            y0: set.raw.rect.y0,
            x1: set.raw.rect.x1,
            y1: set.raw.rect.y1,
            parts,
            lip_reason: set.raw.lip_reason.clone(),
            blush_reason: set.raw.blush_reason.clone(),
        }],
        reason: if set.raw.lip_available || set.raw.blush_available {
            String::new()
        } else {
            "makeup.no_available_part".to_string()
        },
        provider: set.key.provider_version.clone(),
        key: set.key.identity(),
    }
}

impl EditorService {
    /// 隔离测试注入合成美妆供应者；产品路径没有安装者。
    #[doc(hidden)]
    pub fn set_makeup_provider_for_test(
        &self,
        provider: Arc<dyn MakeupProvider>,
    ) -> Result<(), ServiceError> {
        *lock(&self.makeup_provider)? = Some(provider);
        Ok(())
    }

    fn makeup_provider(&self) -> Option<Arc<dyn MakeupProvider>> {
        self.makeup_provider
            .lock()
            .ok()
            .and_then(|slot| slot.clone())
    }

    pub(crate) fn drop_stale_makeup_candidate(&self, state: &crate::ServiceState) {
        if let Ok(mut slot) = self.makeup_slot.lock()
            && slot.candidate.as_ref().is_some_and(|candidate| {
                candidate.ticket.activation != state.activation_id
                    || candidate.ticket.generation != state.analysis.generation
            })
        {
            slot.candidate = None;
        }
    }

    fn confirmed_person_for_makeup(
        &self,
    ) -> Result<(String, String, crate::person::PersonAttachment, u64), ServiceError> {
        let state = lock(&self.state)?;
        let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
        let confirmed_revision = ledger.revision();
        let document = ledger.confirmed();
        let mut regions = document.local_regions.iter().filter(|region| {
            region.enabled
                && matches!(
                    region.geometry,
                    lumicraft_core::RegionGeometry::Person { .. }
                )
        });
        let region = regions
            .next()
            .ok_or(ServiceError::Fault("makeup.person_missing"))?
            .clone();
        if regions.next().is_some() {
            return Err(ServiceError::Fault("makeup.person_multiple"));
        }
        drop(regions);
        let object_id = match &region.geometry {
            lumicraft_core::RegionGeometry::Person { object_id, .. } => object_id.clone(),
            _ => return Err(ServiceError::Fault("makeup.person_missing")),
        };
        let snapshot = lumicraft_io::snapshot_with_document(
            &state
                .session
                .as_ref()
                .ok_or(ServiceError::NoSession)?
                .source,
            document,
            confirmed_revision,
        );
        drop(state);
        let person = crate::person::resolve_person_attachment(self, &snapshot)?
            .ok_or(ServiceError::Fault("makeup.person_missing"))?;
        let mut clean = region;
        clean.params = lumicraft_core::ParamSet::default();
        let canonical =
            lumicraft_core::local::canonical_regions(std::slice::from_ref(&clean), false, false);
        let trim = lumicraft_core::digest(std::slice::from_ref(&canonical));
        let range_id = lumicraft_core::digest(&[
            object_id.clone(),
            person.binding.reference().content_id.clone(),
            trim,
        ]);
        Ok((object_id, range_id, person, confirmed_revision))
    }

    fn live_makeup_key(&self, provider_version: &str) -> Result<AnalysisRequestKey, ServiceError> {
        let state = lock(&self.state)?;
        let session = state.session.as_ref().ok_or(ServiceError::NoSession)?;
        let upstream = lumicraft_io::snapshot_with_document(
            &session.source,
            state
                .ledger
                .as_ref()
                .ok_or(ServiceError::NoSession)?
                .confirmed(),
            state
                .ledger
                .as_ref()
                .ok_or(ServiceError::NoSession)?
                .revision(),
        )
        .upstream_only();
        upstream.validate_params()?;
        Ok(makeup_request_key(
            &crate::analysis::canonical_request(
                upstream.source.as_hex(),
                &upstream.develop_key(),
                session.source.effective_size,
                provider_version,
            ),
            provider_version,
            "",
        ))
    }

    /// 按需为当前方案求一组唇／颊候选，只走 C32 分析工作位。
    ///
    /// # Errors
    /// 没有确认人物、平台不可用、代次失效或预算不足。
    pub fn request_makeup_candidates(&self) -> Result<MakeupDetectionWire, ServiceError> {
        let (person_id, range_id, person, _) = self.confirmed_person_for_makeup()?;
        let base_version = self
            .makeup_provider()
            .map_or_else(VisionMakeupProvider::version, |provider| provider.version());
        let provider_version = format!(
            "{base_version}|person={}|content={}|range={}",
            person_id,
            person.binding.reference().content_id,
            range_id
        );
        let key = self.live_makeup_key(&provider_version)?;
        let (decision, activation) = {
            let mut state = lock(&self.state)?;
            let activation = state.activation_id;
            let decision = state.analysis.request(key.clone(), activation);
            (decision, activation)
        };
        let ticket = match decision {
            crate::analysis::AnalysisDecision::Ready(ticket) => {
                let slot = lock(&self.makeup_slot)?;
                let set = slot.candidate.as_ref().filter(|set| set.ticket == ticket);
                return set
                    .map(candidate_wire)
                    .ok_or(ServiceError::Stale("makeup.candidates"));
            }
            crate::analysis::AnalysisDecision::BusyTicket(_)
            | crate::analysis::AnalysisDecision::Busy(_) => {
                return Err(ServiceError::Busy("makeup.analysis"));
            }
            crate::analysis::AnalysisDecision::Start(ticket) => ticket,
        };
        let admit_key = format!("makeup:{}", key.identity());
        let _permit = match self.admit_task(
            TaskClass::Analysis,
            admit_key,
            Vec::new(),
            TaskPriority::Normal,
            std::time::Duration::from_secs(2),
        ) {
            Ok(permit) => permit,
            Err(error) => {
                let _ = lock(&self.state)?
                    .analysis
                    .finish(&ticket, Err(error.stable_code()));
                return Err(error);
            }
        };
        let outcome = self.prepare_makeup_work(&ticket, &person, &key);
        match outcome {
            Ok((raw, leases)) => {
                let accepted = {
                    let mut state = lock(&self.state)?;
                    let accepted = state.analysis.finish(&ticket, Ok(()));
                    if accepted {
                        lock(&self.makeup_slot)?.candidate = Some(MakeupCandidateSet {
                            ticket: ticket.clone(),
                            key: key.clone(),
                            raw,
                            range_id: range_id.clone(),
                            person_id: person_id.clone(),
                            person_content_id: person.binding.reference().content_id.clone(),
                            _leases: leases,
                        });
                    }
                    accepted
                };
                if !accepted {
                    return Err(ServiceError::Stale("makeup.generation"));
                }
                let _ = activation;
                Ok(candidate_wire(
                    &lock(&self.makeup_slot)?
                        .candidate
                        .clone()
                        .ok_or(ServiceError::Stale("makeup.candidates"))?,
                ))
            }
            Err(error) => {
                let reason = error.stable_code();
                let _ = lock(&self.state)?
                    .analysis
                    .finish(&ticket, Err(reason.clone()));
                Ok(MakeupDetectionWire {
                    candidates: Vec::new(),
                    reason,
                    provider: key.provider_version.clone(),
                    key: key.identity(),
                })
            }
        }
    }

    fn prepare_makeup_work(
        &self,
        ticket: &SlotTicket,
        person: &crate::person::PersonAttachment,
        key: &AnalysisRequestKey,
    ) -> Result<(RawMakeup, Vec<Arc<BudgetLease>>), ServiceError> {
        let snapshot = self.snapshot_of_confirmed()?;
        let plan = RenderPlan::compile(&snapshot.upstream_only(), RenderTarget::Full)?;
        if plan.develop_key() != key.develop_key {
            return Err(ServiceError::Stale("makeup.develop"));
        }
        let session = lock(&self.state)?
            .session
            .clone()
            .ok_or(ServiceError::NoSession)?;
        let bytes = session.verified()?;
        let working = self.working_for(&session.source, &bytes, &plan)?;
        let size = (working.image.width(), working.image.height());
        if size != key.source_size {
            return Err(ServiceError::Stale("makeup.source_size"));
        }
        let srgb = lumicraft_io::to_srgb8(
            &working.image,
            lumicraft_io::AlphaHandling::FlattenOnLinearWhite,
        );
        let proxy = crate::person::downscale(&srgb);
        let proxy_bytes = u64::from(proxy.width)
            .checked_mul(u64::from(proxy.height))
            .and_then(|n| n.checked_mul(4))
            .ok_or(ServiceError::Budget("makeup_proxy_overflow"))?;
        let proxy_lease = Arc::new(self.budget.try_acquire(BudgetKind::External, proxy_bytes)?);
        let raw = match self.makeup_provider() {
            Some(provider) => provider.analyze(&proxy, person.binding.coverage())?,
            None => VisionMakeupProvider.analyze(&proxy, person.binding.coverage())?,
        };
        let raw_bytes = ((raw.lip.as_ref().map_or(0, Vec::len)
            + raw.blush.as_ref().map_or(0, Vec::len)) as u64)
            .checked_mul(4)
            .and_then(|n| n.checked_add(raw.lip_exclusion.len() as u64))
            .and_then(|n| n.checked_add(raw.blush_exclusion.len() as u64))
            .ok_or(ServiceError::Budget("makeup_result_overflow"))?;
        let result_lease = Arc::new(self.budget.try_acquire(BudgetKind::External, raw_bytes)?);
        let _ = ticket;
        Ok((raw, vec![proxy_lease, result_lease]))
    }

    /// 显式确认当前候选：对象、引用与方案修订在同一条件事务落定。
    ///
    /// # Errors
    /// 候选代次失效、方案并发更新、手势／普通保存未结算、写失败。
    #[allow(
        clippy::too_many_lines,
        reason = "权威段按初验、构造、锁内复核三段展开"
    )]
    pub fn confirm_makeup(&self, params: MakeupParams) -> Result<MakeupConfirmWire, ServiceError> {
        use std::time::{SystemTime, UNIX_EPOCH};

        static OBJECT_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        params
            .validate()
            .map_err(|_| ServiceError::Fault("makeup.params"))?;
        let _ = self.variant_info();
        let (candidate, provider_version, person_id, range_id, person_content_id) = {
            let state = lock(&self.state)?;
            let slot = lock(&self.makeup_slot)?;
            let set = slot
                .candidate
                .as_ref()
                .filter(|set| {
                    set.ticket.activation == state.activation_id
                        && set.ticket.generation == state.analysis.generation
                        && state.analysis.key.as_ref() == Some(&set.key)
                })
                .cloned()
                .ok_or(ServiceError::Stale("makeup.candidates"))?;
            (
                set.clone(),
                set.key.provider_version.clone(),
                set.person_id.clone(),
                set.range_id.clone(),
                set.person_content_id.clone(),
            )
        };
        let live = self.live_makeup_key(&provider_version)?;
        if candidate.key != live {
            return Err(ServiceError::Stale("makeup.input"));
        }
        let (revision, variant_id, document, source_kind, versions, archive, expected, binding) = {
            let state = lock(&self.state)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if ledger.is_frozen() {
                return Err(ServiceError::Stale("frozen"));
            }
            let variant_id = state
                .variant
                .as_ref()
                .map_or_else(String::new, |v| v.variant_id.clone());
            let binding = state
                .binding
                .clone()
                .ok_or(ServiceError::Fault("archive.detached"))?;
            let archive = self
                .archive_handle()
                .ok_or(ServiceError::Fault("archive.detached"))?;
            let archived = archive
                .variant_revision_token(
                    &binding,
                    (!variant_id.is_empty()).then_some(variant_id.as_str()),
                )
                .map_err(ServiceError::from)?;
            let snapshot = lumicraft_io::snapshot_with_document(
                &state
                    .session
                    .as_ref()
                    .ok_or(ServiceError::NoSession)?
                    .source,
                ledger.confirmed(),
                ledger.revision(),
            );
            (
                ledger.revision(),
                variant_id,
                ledger.confirmed().clone(),
                state
                    .session
                    .as_ref()
                    .ok_or(ServiceError::NoSession)?
                    .source
                    .source_kind(),
                snapshot.versions.clone(),
                archive,
                archived.map(|_| ledger.revision()),
                binding,
            )
        };
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let object_id = format!(
            "makeup-{nanos:016x}-{}",
            OBJECT_SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        );
        let mut confirmed = document.clone();
        confirmed.makeup = Some(MakeupSlot {
            object_id: object_id.clone(),
            provider_version: candidate.key.provider_version.clone(),
            person_range_id: range_id.clone(),
            interpretation: 1,
            lip_available: candidate.raw.lip_available,
            blush_available: candidate.raw.blush_available,
            params,
        });
        confirmed.schema = confirmed.effective_schema();
        confirmed
            .validate(candidate.key.source_size, source_kind)
            .map_err(|_| ServiceError::Fault("makeup.document"))?;
        let save_versions = versions.for_document(&confirmed);
        let reference = MakeupMaskRef {
            object_id: object_id.clone(),
            schema: lumicraft_core::MAKEUP_MASK_SCHEMA_VERSION,
            source_hex: candidate.key.source_hex.clone(),
            develop_key: candidate.key.develop_key.clone(),
            source_size: candidate.key.source_size,
            rect: candidate.raw.rect,
            width: candidate.raw.width,
            height: candidate.raw.height,
            lip_content_id: candidate.raw.lip.as_ref().map_or_else(String::new, |_| {
                lumicraft_core::digest(&[format!("lip:{object_id}")])
            }),
            blush_content_id: candidate.raw.blush.as_ref().map_or_else(String::new, |_| {
                lumicraft_core::digest(&[format!("blush:{object_id}")])
            }),
            mapping_version: lumicraft_core::MAKEUP_MAPPING_VERSION,
            result_version: result_version(),
            provider_version: candidate.key.provider_version.clone(),
            os_version: VisionMakeupProvider::version(),
            person_object_id: person_id,
            person_content_id,
            person_range_id: range_id.clone(),
            interpretation: 1,
        };
        let lip_map = candidate
            .raw
            .lip
            .as_ref()
            .map(|samples| {
                CoverageMap::new(
                    candidate.key.clone(),
                    candidate.raw.width,
                    candidate.raw.height,
                    candidate.raw.rect,
                    Arc::from(samples.as_slice()),
                )
            })
            .transpose()
            .map_err(|_| ServiceError::Fault("makeup.lip_result"))?;
        let blush_map = candidate
            .raw
            .blush
            .as_ref()
            .map(|samples| {
                CoverageMap::new(
                    candidate.key.clone(),
                    candidate.raw.width,
                    candidate.raw.height,
                    candidate.raw.rect,
                    Arc::from(samples.as_slice()),
                )
            })
            .transpose()
            .map_err(|_| ServiceError::Fault("makeup.blush_result"))?;
        let lip_content = lip_map
            .as_ref()
            .map_or_else(String::new, |map| map.content_id().to_string());
        let blush_content = blush_map
            .as_ref()
            .map_or_else(String::new, |map| map.content_id().to_string());
        let reference = MakeupMaskRef {
            lip_content_id: lip_content,
            blush_content_id: blush_content,
            ..reference
        };
        let stored = crate::archive::StoredMakeupMask::new(
            reference,
            lip_map
                .as_ref()
                .map(|map| (map, candidate.raw.lip_exclusion.as_slice())),
            blush_map
                .as_ref()
                .map(|map| (map, candidate.raw.blush_exclusion.as_slice())),
        );
        // 与 C16 同一权威边界：候选票、范围身份、激活、账本头、手势与普通保存都在此复核。
        let saved = {
            let mut state = lock(&self.state)?;
            let mut slot = lock(&self.makeup_slot)?;
            if state.activation_id != candidate.ticket.activation
                || state.binding.as_ref() != Some(&binding)
                || state.variant.as_ref().map_or("", |v| v.variant_id.as_str()) != variant_id
                || slot
                    .candidate
                    .as_ref()
                    .is_none_or(|active| active.ticket != candidate.ticket)
                || live != candidate.key
            {
                return Err(ServiceError::Stale("makeup.confirm_context"));
            }
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if ledger.is_frozen() || ledger.revision() != revision || ledger.gesture_owned() {
                return Err(ServiceError::Stale("makeup.confirm_revision"));
            }
            if !self.queue.settle(std::time::Duration::ZERO)
                || self.queue.failed_for_binding(&binding, revision).is_some()
            {
                return Err(ServiceError::Busy("makeup.confirm_save"));
            }
            let source = state
                .session
                .as_ref()
                .ok_or(ServiceError::NoSession)?
                .source
                .clone();
            let snapshot = lumicraft_io::snapshot_with_document(&source, &confirmed, revision + 1);
            snapshot.validate_params()?;
            let saved = archive.save_makeup_confirmation(
                &binding,
                (!variant_id.is_empty()).then_some(variant_id.as_str()),
                expected,
                revision + 1,
                &confirmed,
                &save_versions,
                &stored,
            )?;
            state
                .ledger
                .as_mut()
                .ok_or(ServiceError::NoSession)?
                .publish_exact(confirmed.clone(), saved.revision, revision)?;
            state.revision = saved.revision;
            if let Some(variant) = state.variant.as_mut() {
                variant.variant_id.clone_from(&variant_id);
                variant.revision_token.clone_from(&saved.revision_token);
            }
            slot.candidate = None;
            drop(slot);
            state.committed = Some(snapshot);
            self.queue
                .attach(binding.clone(), Some(saved.revision), variant_id.clone());
            self.analysis_invalidate_locked(&mut state);
            saved
        };
        self.sync_preview_generations();
        Ok(MakeupConfirmWire {
            object_id,
            revision: saved.revision,
            document: confirmed,
        })
    }

    /// 确认后改两项强度：走既有手势事务，与撤销／重开同源。
    ///
    /// # Errors
    /// 槽非法、冻结或令牌失效。
    pub fn apply_makeup_slot(
        &self,
        slot: MakeupSlot,
    ) -> Result<crate::CommitOutcome, ServiceError> {
        let token = self.begin_gesture()?;
        self.draft_apply(token, &[crate::EditPatch::Makeup(Some(slot))])?;
        self.draft_commit(token)
    }

    /// 开一次美妆强度手势；拖动中只更新草稿，松手才推进一个修订。
    ///
    /// # Errors
    /// 无会话或冻结。
    pub fn begin_makeup_gesture(&self) -> Result<crate::GestureToken, ServiceError> {
        self.begin_gesture()
    }

    /// 把一次拖动中的强度写进草稿，不改变确认修订。
    ///
    /// # Errors
    /// 令牌失效或槽非法。
    pub fn draft_makeup(
        &self,
        token: crate::GestureToken,
        slot: MakeupSlot,
    ) -> Result<(), ServiceError> {
        self.draft_apply(token, &[crate::EditPatch::Makeup(Some(slot))])?;
        Ok(())
    }

    /// 松手提交本次手势；同值不改变修订。
    ///
    /// # Errors
    /// 令牌失效或保存失败。
    pub fn commit_makeup_gesture(
        &self,
        token: crate::GestureToken,
    ) -> Result<crate::CommitOutcome, ServiceError> {
        self.draft_commit(token)
    }

    /// 取消未提交的手势：离开工具／迟到回执都不写修订。
    ///
    /// # Errors
    /// 令牌不属于当前会话或账本已冻结。
    pub fn cancel_makeup_gesture(&self, token: crate::GestureToken) -> Result<(), ServiceError> {
        self.draft_cancel(token)?;
        Ok(())
    }

    /// 显式移除美妆槽；档库对象保留，便于重开恢复。
    ///
    /// # Errors
    /// 冻结或令牌失效。
    pub fn disable_makeup(&self) -> Result<crate::CommitOutcome, ServiceError> {
        let token = self.begin_gesture()?;
        self.draft_apply(token, &[crate::EditPatch::Makeup(None)])?;
        self.draft_commit(token)
    }
}

/// 按确切方案解析确认美妆对象；缺附件、版本或有效范围不符一律 fail closed。
///
/// # Errors
/// 档库不可用、对象缺失损坏、上游人物不符或预算不足。
pub(crate) fn resolve_makeup_attachment(
    service: &EditorService,
    snapshot: &lumicraft_core::ImagingSnapshot,
    slot: Option<&MakeupSlot>,
    person: Option<&crate::person::PersonAttachment>,
) -> Result<Option<crate::archive::MakeupAttachment>, ServiceError> {
    let Some(slot) = slot else { return Ok(None) };
    if slot.neutral() {
        return Ok(None);
    }
    slot.params
        .validate()
        .map_err(|_| ServiceError::Fault("makeup.params"))?;
    let person = person.ok_or(ServiceError::Fault("makeup.person_missing"))?;
    if slot.person_range_id.is_empty() || slot.interpretation == 0 {
        return Err(ServiceError::Fault("makeup.slot"));
    }
    let archive = service
        .archive_handle()
        .ok_or(ServiceError::Fault("archive.detached"))?;
    let expected = makeup_request_key(
        person.binding.coverage().request(),
        &slot.provider_version,
        &slot.person_range_id,
    );
    if expected.source_hex != snapshot.source.as_hex()
        || expected.develop_key != snapshot.develop_key()
    {
        return Err(ServiceError::Fault("makeup.develop"));
    }
    let (mask, stored) = archive.resolve_makeup_binding(&slot.object_id, &expected)?;
    if mask.reference().person_content_id != person.binding.reference().content_id
        || mask.reference().person_range_id != slot.person_range_id
    {
        return Err(ServiceError::Fault("makeup.person_range"));
    }
    let active = |part| slot.params.strength(part) > 0.0 && slot.available(part);
    if active(MakeupPart::Lip) && mask.coverage(MakeupPart::Lip).is_none() {
        return Err(ServiceError::Fault("makeup.lip_missing"));
    }
    if active(MakeupPart::Blush) && mask.coverage(MakeupPart::Blush).is_none() {
        return Err(ServiceError::Fault("makeup.blush_missing"));
    }
    let lease = Arc::new(archive.makeup_binding_lease(&stored, &service.budget)?);
    Ok(Some(crate::archive::MakeupAttachment {
        binding: MakeupBinding::new(mask, slot.params),
        lease,
    }))
}

/// 桌面壳只读能力状态；不打开图像、不分配候选。
#[must_use]
pub fn vision_version() -> String {
    VisionMakeupProvider::version()
}

#[must_use]
pub fn vision_available() -> bool {
    crate::skin::vision_available()
}

/// 正式美妆供应者的只读句柄；隔离测试可在它外面包捕获适配器。
#[must_use]
pub fn vision_provider() -> Arc<dyn MakeupProvider> {
    Arc::new(VisionMakeupProvider)
}
