//! C15 · 以确认人物为上限的真实离线皮肤候选与类型化规范结果。
//!
//! 平台侧只取方向已校正的有界代理与有界人脸关键点；皮肤扩展、保护约束与
//! S 回投全在这里完成。候选不入档、不进准确成像；只有显式确认后的对象
//! 才由档库持有并在正式编译入口解析。

#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::many_single_char_names,
    clippy::too_many_lines,
    clippy::too_many_arguments,
    reason = "代理栅格与 S 坐标都由有界源尺寸钳制；数值换算集中在适配层"
)]

use std::collections::VecDeque;
use std::ffi::{c_uint, c_void};
use std::fmt::Debug;
use std::sync::Arc;

use crate::analysis::AnalysisTicket as SlotTicket;
use crate::budget::BudgetLease;

use lumicraft_core::{
    ANALYSIS_SPEC_VERSION, AnalysisRequestKey, CoverageMap, CoverageRect, EditDocument, RenderPlan,
    RenderTarget, SKIN_COVERAGE_RESULT_TYPE, SKIN_RESULT_VERSION, SkinBinding, SkinMask,
    SkinMaskRef, SkinParams, SkinSlot, SkinSpot, SkinStroke,
};

use crate::budget::BudgetKind;
use crate::error::ServiceError;
use crate::person::ProxyImage;
use crate::{EditorService, TaskClass, TaskPriority, lock};

const MAX_FACES: u32 = 2;
const MAX_POINTS: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq)]
#[repr(C)]
pub struct FaceRect {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) width: f32,
    pub(crate) height: f32,
    pub(crate) confidence: f32,
    #[allow(dead_code)]
    pub(crate) roll: f32,
}

#[allow(unsafe_code)]
type PointCallback = unsafe extern "C" fn(c_uint, c_uint, c_uint, f32, f32, *mut c_void);

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
#[link(name = "lc_vision_bridge", kind = "static")]
unsafe extern "C" {
    fn lc_vision_face_capabilities(revision: *mut c_uint) -> i32;
    fn lc_vision_face_landmarks(
        rgba: *const u8,
        width: c_uint,
        height: c_uint,
        capacity: c_uint,
        out: *mut FaceRect,
        out_count: *mut c_uint,
        callback: PointCallback,
        ctx: *mut c_void,
    ) -> i32;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LandmarkPart {
    FaceContour,
    LeftEye,
    RightEye,
    LeftEyebrow,
    RightEyebrow,
    OuterLips,
    InnerLips,
    Nose,
    NoseCrest,
    MedianLine,
    LeftPupil,
    RightPupil,
}

impl LandmarkPart {
    fn from_code(code: u32) -> Option<Self> {
        Some(match code {
            0 => Self::FaceContour,
            1 => Self::LeftEye,
            2 => Self::RightEye,
            3 => Self::LeftEyebrow,
            4 => Self::RightEyebrow,
            5 => Self::OuterLips,
            6 => Self::InnerLips,
            7 => Self::Nose,
            8 => Self::NoseCrest,
            9 => Self::MedianLine,
            10 => Self::LeftPupil,
            11 => Self::RightPupil,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Landmark {
    pub(crate) face: u32,
    pub(crate) part: LandmarkPart,
    /// 人脸框内的归一化坐标；y 向上。
    pub(crate) x: f32,
    pub(crate) y: f32,
}

#[derive(Debug, Clone)]
pub(crate) struct FaceObservation {
    pub(crate) rect: FaceRect,
    pub(crate) points: Vec<Landmark>,
}

/// 原始桥接观测：保留点序与溢出／截断状态，供 C17 等消费者独立判定。
#[derive(Debug, Clone)]
pub(crate) struct LandmarkObservation {
    pub(crate) face: FaceObservation,
    /// 关键点收集达到上限后仍有未收点；观测不可用于需要完整轮廓的部位。
    pub(crate) overflow: bool,
    /// 人脸列表被容量截断；不能归属为单人。
    pub(crate) truncated_faces: bool,
}

#[derive(Debug, Default)]
struct LandmarkCollector {
    points: Vec<Landmark>,
    overflow: bool,
}

#[derive(Debug, Clone)]
pub struct RawSkin {
    pub width: u32,
    pub height: u32,
    pub rect: CoverageRect,
    pub samples: Vec<f32>,
    pub exclusion: Vec<u8>,
    pub fraction: f32,
}

/// 当前代次的皮肤候选集；只有确认提交成功后才转成档库对象。
#[derive(Debug, Default)]
pub(crate) struct SkinSlotState {
    pub(crate) candidate: Option<SkinCandidateSet>,
}

#[derive(Debug, Clone)]
pub(crate) struct SkinCandidateSet {
    pub(crate) ticket: SlotTicket,
    pub(crate) key: AnalysisRequestKey,
    pub(crate) raw: RawSkin,
    pub(crate) _leases: Vec<Arc<BudgetLease>>,
}

/// 平台适配只吃有界代理和唯一确认人物的规范覆盖；不认识档库或方案。
pub trait SkinProvider: Send + Sync + Debug {
    fn version(&self) -> String;

    /// 返回零或一个可应用候选；多脸、不可归属或保护不足都明确拒绝。
    ///
    /// # Errors
    ///
    /// 平台不可用、人脸归属失败、多脸、保护不足或可用皮肤不足。
    fn analyze(&self, proxy: &ProxyImage, person: &CoverageMap) -> Result<RawSkin, ServiceError>;
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct VisionSkinProvider;

impl VisionSkinProvider {
    pub(crate) fn version() -> String {
        let mut revision = 0u32;
        #[cfg(target_os = "macos")]
        {
            #[allow(unsafe_code)]
            unsafe {
                let _ = lc_vision_face_capabilities(std::ptr::from_mut(&mut revision));
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            revision = 0;
        }
        // FIX07：只给新生成的候选换基础供应者版本段；人物绑定／内容依赖与
        // 已确认槽的原版本解释均不变，旧 ready 不供新版命中。
        format!("vision.face.rev{revision}|edgescreen.1")
    }

    pub(crate) fn available() -> bool {
        let mut revision = 0u32;
        #[cfg(target_os = "macos")]
        {
            #[allow(unsafe_code)]
            unsafe {
                lc_vision_face_capabilities(std::ptr::from_mut(&mut revision)) == 0 && revision > 0
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = revision;
            false
        }
    }
}

#[allow(unsafe_code)]
unsafe extern "C" fn collect_point(
    face: c_uint,
    part: c_uint,
    _index: c_uint,
    x: f32,
    y: f32,
    ctx: *mut c_void,
) {
    if ctx.is_null() {
        return;
    }
    let Some(part) = LandmarkPart::from_code(part) else {
        return;
    };
    let collector = unsafe { &mut *(ctx.cast::<LandmarkCollector>()) };
    if collector.points.len() < MAX_POINTS {
        collector.points.push(Landmark { face, part, x, y });
    } else {
        collector.overflow = true;
    }
}

/// 原始 Vision 观测；非 macOS 或平台不可用时 fail closed。
///
/// # Errors
/// 平台不可用、无人脸、多脸、列表截断或关键点不足。
#[allow(
    unused_assignments,
    reason = "非 macOS 构建没有桥接返回码，截断标记保持默认值"
)]
pub(crate) fn observe_landmarks(proxy: &ProxyImage) -> Result<LandmarkObservation, ServiceError> {
    if !VisionSkinProvider::available() {
        return Err(ServiceError::Fault("skin.provider_unavailable"));
    }
    let mut faces = vec![
        FaceRect {
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
            confidence: 0.0,
            roll: 0.0,
        };
        MAX_FACES as usize
    ];
    let mut collector = LandmarkCollector {
        points: Vec::with_capacity(MAX_POINTS),
        overflow: false,
    };
    let mut count = 0u32;
    let mut truncated = false;
    #[cfg(target_os = "macos")]
    {
        #[allow(unsafe_code)]
        let code = unsafe {
            lc_vision_face_landmarks(
                proxy.rgba.as_ptr(),
                proxy.width,
                proxy.height,
                MAX_FACES,
                faces.as_mut_ptr(),
                std::ptr::from_mut(&mut count),
                collect_point,
                std::ptr::from_mut(&mut collector).cast::<c_void>(),
            )
        };
        if code == 1 {
            return Err(ServiceError::Fault("skin.provider_unavailable"));
        }
        if code == 2 || count == 0 {
            return Err(ServiceError::Fault("skin.no_face"));
        }
        truncated = code == 4;
        if code != 0 && code != 4 {
            return Err(ServiceError::Fault("skin.landmark_failed"));
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (&mut faces, &mut count, &mut collector);
        return Err(ServiceError::Fault("skin.provider_unavailable"));
    }
    if count > 1 {
        return Err(ServiceError::Fault("skin.multiple_faces"));
    }
    let face = FaceObservation {
        rect: faces[0],
        points: collector
            .points
            .into_iter()
            .filter(|point| point.face == 0)
            .collect(),
    };
    if face.rect.width <= 0.0 || face.rect.height <= 0.0 || face.points.len() < 24 {
        return Err(ServiceError::Fault("skin.landmark_insufficient"));
    }
    Ok(LandmarkObservation {
        face,
        overflow: collector.overflow,
        truncated_faces: truncated,
    })
}

impl SkinProvider for VisionSkinProvider {
    fn version(&self) -> String {
        Self::version()
    }

    fn analyze(&self, proxy: &ProxyImage, person: &CoverageMap) -> Result<RawSkin, ServiceError> {
        let observed = observe_landmarks(proxy)?;
        derive_skin(proxy, person, &observed.face)
    }
}

/// 把人脸框内的归一化关键点投到代理像素中心（左上原点，y 向下）。
#[must_use]
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "关键点与框都来自有界代理，坐标先钳到代理范围"
)]
fn landmark_pixel(point: &Landmark, face: &FaceRect, proxy: (u32, u32)) -> (u32, u32) {
    let (w, h) = proxy;
    let x = (face.x + point.x * face.width) * w as f32;
    let y = (1.0 - (face.y + point.y * face.height)) * h as f32;
    (
        (x.round().max(0.0) as u32).min(w.saturating_sub(1)),
        (y.round().max(0.0) as u32).min(h.saturating_sub(1)),
    )
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Color {
    r: f64,
    b: f64,
    y: f64,
}

#[allow(clippy::cast_precision_loss, reason = "8-bit 通道换算到 f64 精确")]
fn color_at(proxy: &ProxyImage, x: u32, y: u32) -> Color {
    let at = ((y as usize) * (proxy.width as usize) + x as usize) * 4;
    let r = f64::from(proxy.rgba[at]);
    let g = f64::from(proxy.rgba[at + 1]);
    let b = f64::from(proxy.rgba[at + 2]);
    let sum = (r + g + b).max(1.0);
    Color {
        r: r / sum,
        b: b / sum,
        y: (0.2126 * r + 0.7152 * g + 0.0722 * b) / 255.0,
    }
}

fn color_distance(a: Color, b: Color) -> f64 {
    let cr = (a.r - b.r) * 2.4;
    let cb = (a.b - b.b) * 2.4;
    let cy = (a.y - b.y).abs();
    (cr * cr + cb * cb + cy * cy * 0.6).sqrt()
}

/// 皮肤的红蓝色度差下限，按种子色度成比例。
///
/// 纯色距离会把浅色衣料（近中性、明暗与皮肤接近）当成皮肤；真实皮肤的红分量
/// 相对蓝分量有稳定优势。用种子色度设下限，只排除「比面部皮肤更中性」的像素，
/// 不排除阴影里的深肤色。
#[must_use]
const fn chroma_floor(seed: Color) -> f64 {
    ((seed.r - seed.b) * 0.78).max(0.045)
}

#[allow(clippy::cast_precision_loss, reason = "8-bit 通道换算到 f64 精确")]
fn has_skin_chroma(color: Color, floor: f64) -> bool {
    color.r - color.b >= floor
}

/// 暖色非皮肤（帽沿、编织纹理）筛除的局部边缘判据。
///
/// 只看既有光照归一代理上的连续边缘强度与方向集中度，再与唯一人脸框的
/// 相对位置核对；不以色度或连通域大小单独收紧。阈值来自 FIX07 T01 在两张
/// 授权样片上、看修后结果之前登记的基线统计。
const EDGE_SCREEN_MAGNITUDE: f64 = 0.13;
const EDGE_SCREEN_CONCENTRATION: f64 = 0.35;

#[derive(Debug, Default, Clone)]
struct EdgeComponentStat {
    count: u32,
    cx: f64,
    cy: f64,
    magnitude: f64,
    cos_sum: f64,
    sin_sum: f64,
    angles: u32,
}

/// 按连通域汇总局部边缘特征，返回每个域是否应整片退出新候选。
#[allow(
    clippy::cast_precision_loss,
    reason = "代理尺寸有界，统计量仅在候选阶段使用"
)]
fn screen_by_local_edges(
    proxy: &ProxyImage,
    w: u32,
    h: u32,
    samples: &[f32],
    component: &[u32],
    face: &FaceRect,
) -> Vec<bool> {
    let mut stats = vec![EdgeComponentStat::default(); 1];
    for (at, value) in samples.iter().enumerate() {
        if *value <= 0.2 {
            continue;
        }
        let id = component[at] as usize;
        if id == 0 {
            continue;
        }
        if stats.len() <= id {
            stats.resize(id + 1, EdgeComponentStat::default());
        }
        let x = (at % w as usize) as u32;
        let y = (at / w as usize) as u32;
        let stat = &mut stats[id];
        stat.count += 1;
        stat.cx += f64::from(x);
        stat.cy += f64::from(y);
        if x == 0 || y == 0 || x + 1 >= w || y + 1 >= h {
            continue;
        }
        let lum = |xx: u32, yy: u32| color_at(proxy, xx, yy).y;
        let gx = lum(x + 1, y) - lum(x - 1, y);
        let gy = lum(x, y + 1) - lum(x, y - 1);
        stat.magnitude += gx.hypot(gy);
        if gx.hypot(gy) > 0.005 {
            let angle = gy.atan2(gx) * 2.0;
            stat.cos_sum += angle.cos();
            stat.sin_sum += angle.sin();
            stat.angles += 1;
        }
    }
    let left = f64::from(face.x) * f64::from(w);
    let right = f64::from(face.x + face.width) * f64::from(w);
    let bottom = (1.0 - f64::from(face.y)) * f64::from(h);
    stats
        .iter()
        .map(|stat| {
            if stat.count == 0 || stat.angles == 0 {
                return false;
            }
            let cx = stat.cx / f64::from(stat.count);
            let cy = stat.cy / f64::from(stat.count);
            let mean_magnitude = stat.magnitude / f64::from(stat.count);
            let concentration = stat.cos_sum.hypot(stat.sin_sum) / f64::from(stat.angles);
            // 人脸框内（脸颊/鼻梁）与脸以下的肢体不走这条窄规则。
            let outside_face = cx < left || cx > right;
            outside_face
                && cy < bottom
                && mean_magnitude >= EDGE_SCREEN_MAGNITUDE
                && concentration <= EDGE_SCREEN_CONCENTRATION
        })
        .collect()
}

/// 从唯一人脸与确认人物覆盖导出有界皮肤候选。
#[allow(
    clippy::too_many_lines,
    reason = "保护、种子、扩展和回投按顺序共用一张有界栅格"
)]
fn derive_skin(
    proxy: &ProxyImage,
    person: &CoverageMap,
    face: &FaceObservation,
) -> Result<RawSkin, ServiceError> {
    let (w, h) = (proxy.width, proxy.height);
    let count = (w as usize).saturating_mul(h as usize);
    if count == 0 || count > 4_000_000 {
        return Err(ServiceError::Fault("skin.proxy_size"));
    }
    let (sw, sh) = person.request().source_size;
    let person_weight = |x: u32, y: u32| -> f32 {
        let sx = (f64::from(x) + 0.5) * f64::from(sw) / f64::from(w);
        let sy = (f64::from(y) + 0.5) * f64::from(sh) / f64::from(h);
        person.weight_at(sx as f32, sy as f32)
    };
    // 1) 硬排除：眼、眉、唇、发际保护带，以及人脸轮廓外邻域。
    let mut exclusion = vec![0u8; count];
    let mut mark = |x: u32, y: u32, margin: u32| {
        for yy in y.saturating_sub(margin)..=(y + margin).min(h - 1) {
            for xx in x.saturating_sub(margin)..=(x + margin).min(w - 1) {
                exclusion[yy as usize * w as usize + xx as usize] = 1;
            }
        }
    };
    let regions = [
        LandmarkPart::LeftEye,
        LandmarkPart::RightEye,
        LandmarkPart::LeftEyebrow,
        LandmarkPart::RightEyebrow,
        LandmarkPart::OuterLips,
        LandmarkPart::InnerLips,
    ];
    for point in &face.points {
        if !regions.contains(&point.part) {
            continue;
        }
        let (px, py) = landmark_pixel(point, &face.rect, (w, h));
        let margin = match point.part {
            LandmarkPart::LeftEye | LandmarkPart::RightEye => ((w as f32) * 0.007).round() as u32,
            LandmarkPart::OuterLips | LandmarkPart::InnerLips => {
                ((w as f32) * 0.006).round() as u32
            }
            _ => ((w as f32) * 0.004).round() as u32,
        }
        .max(1);
        mark(px, py, margin);
    }
    let brow_top = face
        .points
        .iter()
        .filter(|p| {
            matches!(
                p.part,
                LandmarkPart::LeftEyebrow | LandmarkPart::RightEyebrow
            )
        })
        .map(|p| landmark_pixel(p, &face.rect, (w, h)).1)
        .min()
        .unwrap_or(h);
    let face_px_top = ((1.0 - (face.rect.y + face.rect.height)) * h as f32).max(0.0) as u32;
    let hairline = brow_top.saturating_sub(((face.rect.height * h as f32) * 0.12).round() as u32);
    for y in face_px_top..=hairline.min(h - 1) {
        let x0 = (face.rect.x * w as f32).max(0.0) as u32;
        let x1 = (((face.rect.x + face.rect.width) * w as f32).round() as u32).min(w - 1);
        for x in x0..=x1 {
            exclusion[y as usize * w as usize + x as usize] = 1;
        }
    }

    // 2) 可信种子：两颊与鼻梁；随后在人物内补低梯度同色邻域覆盖裸露肢体。
    let mut seeds: Vec<(u32, u32)> = Vec::new();
    let mut add_seed = |x: u32, y: u32| {
        if exclusion[y as usize * w as usize + x as usize] == 0 && person_weight(x, y) >= 0.6 {
            seeds.push((x, y));
        }
    };
    let eye_points: Vec<_> = face
        .points
        .iter()
        .filter(|p| matches!(p.part, LandmarkPart::LeftEye | LandmarkPart::RightEye))
        .collect();
    let lip_points: Vec<_> = face
        .points
        .iter()
        .filter(|p| matches!(p.part, LandmarkPart::OuterLips))
        .collect();
    if let (Some(eye), Some(lip)) = (eye_points.first(), lip_points.first()) {
        let (_, ey) = landmark_pixel(eye, &face.rect, (w, h));
        let (_, ly) = landmark_pixel(lip, &face.rect, (w, h));
        let cheek_y = ey.midpoint(ly);
        let face_center = ((face.rect.x + face.rect.width * 0.5) * w as f32).round() as u32;
        let offset = ((face.rect.width * w as f32) * 0.18).round().max(2.0) as u32;
        add_seed(face_center.saturating_sub(offset), cheek_y);
        add_seed((face_center + offset).min(w - 1), cheek_y);
    }
    for point in &face.points {
        if matches!(point.part, LandmarkPart::NoseCrest) {
            let (px, py) = landmark_pixel(point, &face.rect, (w, h));
            add_seed(px, py);
        }
    }
    if seeds.len() < 3 {
        return Err(ServiceError::Fault("skin.seeds_outside_person"));
    }
    let seed_color = {
        let mut r = 0.0;
        let mut b = 0.0;
        let mut y = 0.0;
        let mut n = 0.0;
        for (x, sy) in seeds.iter().take(2) {
            for dy in -2i32..=2 {
                for dx in -2i32..=2 {
                    let px = (*x as i32 + dx).clamp(0, w as i32 - 1) as u32;
                    let py = (*sy as i32 + dy).clamp(0, h as i32 - 1) as u32;
                    let c = color_at(proxy, px, py);
                    r += c.r;
                    b += c.b;
                    y += c.y;
                    n += 1.0;
                }
            }
        }
        Color {
            r: r / n,
            b: b / n,
            y: y / n,
        }
    };
    let floor = chroma_floor(seed_color);

    // 3) 相似色 + 有限边缘扩展：只在人物内、非排除区传播，不跨发丝与衣物。
    let threshold = 0.20f64;
    let mut samples = vec![0.0f32; count];
    let mut visited = vec![0u8; count];
    let mut queue = VecDeque::new();
    for y in (2..h - 2).step_by(4) {
        for x in (2..w - 2).step_by(4) {
            let at = y as usize * w as usize + x as usize;
            if exclusion[at] != 0 || person_weight(x, y) < 0.6 {
                continue;
            }
            let color = color_at(proxy, x, y);
            if color_distance(color, seed_color) > 0.10 || !has_skin_chroma(color, floor) {
                continue;
            }
            let edge = color_distance(color_at(proxy, x - 1, y), color_at(proxy, x + 1, y)).max(
                color_distance(color_at(proxy, x, y - 1), color_at(proxy, x, y + 1)),
            );
            if edge < 0.055 {
                seeds.push((x, y));
            }
        }
    }
    for (x, y) in &seeds {
        let at = *y as usize * w as usize + *x as usize;
        if visited[at] == 0 {
            visited[at] = 1;
            queue.push_back((*x, *y));
        }
    }
    while let Some((x, y)) = queue.pop_front() {
        let at = y as usize * w as usize + x as usize;
        let color = color_at(proxy, x, y);
        let distance = color_distance(color, seed_color);
        let chroma = if has_skin_chroma(color, floor) {
            1.0
        } else {
            0.0
        };
        let weight = ((1.0 - distance / threshold).clamp(0.0, 1.0) as f32)
            * person_weight(x, y)
            * chroma as f32;
        if weight <= 0.04 {
            continue;
        }
        samples[at] = weight;
        if x > 0 {
            enqueue(
                x - 1,
                y,
                proxy,
                w,
                h,
                &mut visited,
                &mut queue,
                &exclusion,
                seed_color,
                floor,
                threshold,
                &person_weight,
            );
        }
        if x + 1 < w {
            enqueue(
                x + 1,
                y,
                proxy,
                w,
                h,
                &mut visited,
                &mut queue,
                &exclusion,
                seed_color,
                floor,
                threshold,
                &person_weight,
            );
        }
        if y > 0 {
            enqueue(
                x,
                y - 1,
                proxy,
                w,
                h,
                &mut visited,
                &mut queue,
                &exclusion,
                seed_color,
                floor,
                threshold,
                &person_weight,
            );
        }
        if y + 1 < h {
            enqueue(
                x,
                y + 1,
                proxy,
                w,
                h,
                &mut visited,
                &mut queue,
                &exclusion,
                seed_color,
                floor,
                threshold,
                &person_weight,
            );
        }
    }
    // 连通域过滤：衣物花纹上的零散相似色斑不构成可信皮肤岛。
    let mut component = vec![0u32; count];
    let mut sizes: Vec<u32> = Vec::new();
    for start in 0..count {
        if samples[start] <= 0.2 || component[start] != 0 {
            continue;
        }
        let id = sizes.len() as u32 + 1;
        let mut stack = vec![start];
        let mut size = 0u32;
        component[start] = id;
        while let Some(at) = stack.pop() {
            size += 1;
            let x = (at % w as usize) as u32;
            let y = (at / w as usize) as u32;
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
                if samples[next] > 0.2 && component[next] == 0 {
                    component[next] = id;
                    stack.push(next);
                }
            }
        }
        sizes.push(size);
    }
    let largest = sizes.iter().copied().max().unwrap_or(0);
    // FIX07-01：只筛新生成的候选，且只筛整片暖色非皮肤域；已确认皮肤对象、
    // 旧出片快照与档库解释都不经过这里。
    let screened = screen_by_local_edges(proxy, w, h, &samples, &component, &face.rect);
    for (index, value) in samples.iter_mut().enumerate() {
        let id = component[index] as usize;
        if id == 0
            || sizes[id - 1] < largest / 64
            || sizes[id - 1] < 64
            || screened.get(id).copied().unwrap_or(false)
        {
            *value = 0.0;
        }
    }
    let valid = samples.iter().filter(|v| **v > 0.04).count();
    if valid < 24 {
        return Err(ServiceError::Fault("skin.insufficient"));
    }
    // 扩展后给非可信边界一圈保护，禁止手加跨入邻接带。
    let mut border = exclusion;
    for y in 1..h.saturating_sub(1) {
        for x in 1..w.saturating_sub(1) {
            let at = y as usize * w as usize + x as usize;
            if samples[at] > 0.04 {
                continue;
            }
            let near = samples[at - 1] > 0.04
                || samples[at + 1] > 0.04
                || samples[at - w as usize] > 0.04
                || samples[at + w as usize] > 0.04;
            if near && person_weight(x, y) > 0.1 {
                border[at] = 1;
            }
        }
    }
    Ok(RawSkin {
        width: w,
        height: h,
        rect: CoverageRect {
            x0: 0,
            y0: 0,
            x1: w,
            y1: h,
        },
        samples,
        exclusion: border,
        fraction: valid as f32 / count.max(1) as f32,
    })
}

#[allow(clippy::too_many_arguments)]
fn enqueue(
    x: u32,
    y: u32,
    proxy: &ProxyImage,
    w: u32,
    _h: u32,
    visited: &mut [u8],
    queue: &mut VecDeque<(u32, u32)>,
    exclusion: &[u8],
    seed: Color,
    floor: f64,
    threshold: f64,
    person_weight: &impl Fn(u32, u32) -> f32,
) {
    let at = y as usize * w as usize + x as usize;
    if at >= visited.len() || visited[at] != 0 || exclusion[at] != 0 || person_weight(x, y) < 0.4 {
        return;
    }
    let color = color_at(proxy, x, y);
    if color_distance(color, seed) > threshold * 0.9 || !has_skin_chroma(color, floor) {
        return;
    }
    visited[at] = 1;
    queue.push_back((x, y));
}

/// 把代理栅格回投到 S 的规范皮肤请求键。
#[must_use]
pub(crate) fn skin_request_key(person: &AnalysisRequestKey, version: &str) -> AnalysisRequestKey {
    AnalysisRequestKey {
        source_hex: person.source_hex.clone(),
        develop_key: person.develop_key.clone(),
        source_size: person.source_size,
        result_type: SKIN_COVERAGE_RESULT_TYPE.to_string(),
        provider_version: version.to_string(),
        spec_version: ANALYSIS_SPEC_VERSION,
    }
}

/// 构造规范覆盖对象时使用的结果版本，不随当前供应者系统版本变化。
#[must_use]
pub(crate) const fn result_version() -> u32 {
    SKIN_RESULT_VERSION
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn chroma_floor_rejects_neutral_fabric_but_keeps_skin() {
        let seed = Color {
            r: 0.38,
            b: 0.28,
            y: 0.6,
        };
        let floor = chroma_floor(seed);
        let skin = Color {
            r: 0.37,
            b: 0.27,
            y: 0.55,
        };
        let fabric = Color {
            r: 0.35,
            b: 0.30,
            y: 0.78,
        };
        assert!(has_skin_chroma(skin, floor), "肤色必须过色度下限");
        assert!(!has_skin_chroma(fabric, floor), "近中性浅色衣料必须被排除");
        let dark_seed = Color {
            r: 0.34,
            b: 0.32,
            y: 0.2,
        };
        assert!(
            chroma_floor(dark_seed) >= 0.045,
            "下限有绝对底，避免暗场失效"
        );
    }

    #[test]
    fn local_edge_screen_drops_only_warm_texture_outside_the_face() {
        const W: u32 = 24;
        const H: u32 = 24;
        let mut rgba = vec![128u8; (W * H * 4) as usize];
        for y in 2..8 {
            for x in 2..8 {
                let at = ((y * W + x) * 4) as usize;
                let value = if (x + y) % 2 == 0 { 240 } else { 24 };
                rgba[at] = value;
                rgba[at + 1] = value;
                rgba[at + 2] = value;
            }
        }
        let proxy = crate::person::ProxyImage {
            width: W,
            height: H,
            rgba,
        };
        let mut samples = vec![0.0f32; (W * H) as usize];
        let mut component = vec![0u32; (W * H) as usize];
        for y in 2..8 {
            for x in 2..8 {
                let at = (y * W + x) as usize;
                samples[at] = 0.8;
                component[at] = 1;
            }
        }
        for y in 8..16 {
            for x in 12..20 {
                let at = (y * W + x) as usize;
                samples[at] = 0.8;
                component[at] = 2;
            }
        }
        // 人脸框覆盖右下的平滑皮肤区；左上编织纹理在框外且在框底之上。
        let face = FaceRect {
            x: 0.45,
            y: 0.333,
            width: 0.4,
            height: 0.333,
            confidence: 1.0,
            roll: 0.0,
        };
        let screened = screen_by_local_edges(&proxy, W, H, &samples, &component, &face);
        assert_eq!(screened.len(), 3);
        assert!(screened[1], "框外高梯度低方向一致性的暖色纹理必须整片退出");
        assert!(!screened[2], "人脸框内的皮肤不得被这条窄规则命中");
    }

    #[test]
    fn landmarks_map_to_proxy_top_left_origin() {
        let face = FaceRect {
            x: 0.5,
            y: 0.5,
            width: 0.2,
            height: 0.2,
            confidence: 1.0,
            roll: 0.0,
        };
        let point = Landmark {
            face: 0,
            part: LandmarkPart::LeftPupil,
            x: 0.0,
            y: 0.0,
        };
        // Vision 关键点在人脸框内 y 向上；框左下角投到图像 y=0.5 处。
        assert_eq!(landmark_pixel(&point, &face, (100, 100)), (50, 50));
    }
}

/// 桌面壳只读能力状态；不打开图像、不分配候选。
#[must_use]
pub fn vision_version() -> String {
    VisionSkinProvider::version()
}

#[must_use]
pub fn vision_available() -> bool {
    VisionSkinProvider::available()
}

/// 供 UI 点选的皮肤候选；`handle` 只在本代候选集内有效，不进存档。
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkinCandidateWire {
    pub handle: String,
    pub x0: u32,
    pub y0: u32,
    pub x1: u32,
    pub y1: u32,
    pub coverage: f32,
    pub excluded_fraction: f32,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkinDetectionWire {
    pub candidates: Vec<SkinCandidateWire>,
    /// 无可应用候选时的稳定原因码；成功为空串。
    pub reason: String,
    pub provider: String,
    pub key: String,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkinConfirmWire {
    pub object_id: String,
    pub revision: u64,
    pub document: EditDocument,
}

impl EditorService {
    /// 供隔离测试注入合成皮肤供应者；产品路径没有安装者。
    #[doc(hidden)]
    pub fn set_skin_provider_for_test(
        &self,
        provider: Arc<dyn SkinProvider>,
    ) -> Result<(), ServiceError> {
        *lock(&self.skin_provider)? = Some(provider);
        Ok(())
    }

    fn skin_provider(&self) -> Option<Arc<dyn SkinProvider>> {
        self.skin_provider.lock().ok().and_then(|slot| slot.clone())
    }

    /// 当前方案唯一已确认、启用且几何有效的人物对象；局部效果为零也可以用。
    fn confirmed_person_object(
        &self,
    ) -> Result<(String, crate::person::PersonAttachment), ServiceError> {
        let state = lock(&self.state)?;
        let document = state
            .ledger
            .as_ref()
            .ok_or(ServiceError::NoSession)?
            .confirmed();
        let mut ids = document
            .local_regions
            .iter()
            .filter_map(|region| match &region.geometry {
                lumicraft_core::RegionGeometry::Person { object_id, .. } if region.enabled => {
                    Some(object_id.clone())
                }
                _ => None,
            });
        let Some(id) = ids.next() else {
            return Err(ServiceError::Fault("skin.person_missing"));
        };
        if ids.next().is_some() {
            return Err(ServiceError::Fault("skin.person_multiple"));
        }
        let snapshot = lumicraft_io::snapshot_with_document(
            &state
                .session
                .as_ref()
                .ok_or(ServiceError::NoSession)?
                .source,
            document,
            state
                .ledger
                .as_ref()
                .ok_or(ServiceError::NoSession)?
                .revision(),
        );
        drop(state);
        let attachment = crate::person::resolve_person_attachment(self, &snapshot)?
            .ok_or(ServiceError::Fault("skin.person_missing"))?;
        Ok((id, attachment))
    }

    /// 按需为当前方案求一个皮肤候选。只走 C32 分析工作位，不提交编辑。
    ///
    /// # Errors
    ///
    /// 没有确认人物、平台不可用、多脸／归属失败、保护不足、预算或代次失效。
    pub fn request_skin_candidates(&self) -> Result<SkinDetectionWire, ServiceError> {
        let (person_id, person) = self.confirmed_person_object()?;
        let base_version = self
            .skin_provider()
            .map_or_else(VisionSkinProvider::version, |provider| provider.version());
        let provider_version = format!(
            "{base_version}|person={}|content={}",
            person_id,
            person.binding.reference().content_id.clone()
        );
        let (key, decision, session) = {
            let version = provider_version.clone();
            let mut state = lock(&self.state)?;
            let session = state
                .session
                .as_ref()
                .ok_or(ServiceError::NoSession)?
                .clone();
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            let snapshot = lumicraft_io::snapshot_with_document(
                &session.source,
                ledger.confirmed(),
                ledger.revision(),
            );
            let upstream = snapshot.upstream_only();
            upstream.validate_params()?;
            let mut key = crate::analysis::canonical_request(
                upstream.source.as_hex(),
                &upstream.develop_key(),
                session.source.effective_size,
                &version,
            );
            key.result_type = SKIN_COVERAGE_RESULT_TYPE.to_string();
            let activation = state.activation_id;
            let decision = state.analysis.request(key.clone(), activation);
            (key, decision, session)
        };
        let ticket = match decision {
            crate::analysis::AnalysisDecision::Ready(ticket) => {
                let slot = lock(&self.skin_slot)?;
                let set = slot
                    .candidate
                    .as_ref()
                    .filter(|set| set.ticket == ticket)
                    .ok_or(ServiceError::Stale("skin.candidates"))?;
                return Ok(candidate_wire(set, &key));
            }
            crate::analysis::AnalysisDecision::BusyTicket(_)
            | crate::analysis::AnalysisDecision::Busy(_) => {
                return Err(ServiceError::Busy("skin.analysis"));
            }
            crate::analysis::AnalysisDecision::Start(ticket) => ticket,
        };
        let admit_key = format!("skin:{}", key.identity());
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
        let outcome = self.prepare_skin_work(&session, &ticket, &person);
        match outcome {
            Ok((raw, leases)) => {
                let accepted = {
                    let mut state = lock(&self.state)?;
                    let accepted = state.analysis.finish(&ticket, Ok(()));
                    if accepted {
                        lock(&self.skin_slot)?.candidate = Some(SkinCandidateSet {
                            ticket: ticket.clone(),
                            key: key.clone(),
                            raw,
                            _leases: leases,
                        });
                    }
                    accepted
                };
                if !accepted {
                    return Err(ServiceError::Stale("skin.generation"));
                }
                Ok(candidate_wire(
                    &lock(&self.skin_slot)?
                        .candidate
                        .clone()
                        .ok_or(ServiceError::Stale("skin.candidates"))?,
                    &key,
                ))
            }
            Err(error) => {
                let reason = error.stable_code();
                let _ = lock(&self.state)?
                    .analysis
                    .finish(&ticket, Err(reason.clone()));
                Ok(SkinDetectionWire {
                    candidates: Vec::new(),
                    reason,
                    provider: provider_version,
                    key: key.identity(),
                })
            }
        }
    }

    fn prepare_skin_work(
        &self,
        session: &Arc<crate::Session>,
        ticket: &SlotTicket,
        person: &crate::person::PersonAttachment,
    ) -> Result<(RawSkin, Vec<Arc<BudgetLease>>), ServiceError> {
        let snapshot = {
            let state = lock(&self.state)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            lumicraft_io::snapshot_with_document(
                &session.source,
                ledger.confirmed(),
                ledger.revision(),
            )
        };
        let plan = RenderPlan::compile(&snapshot.upstream_only(), RenderTarget::Full)?;
        if plan.develop_key() != ticket.key.develop_key {
            return Err(ServiceError::Stale("skin.develop"));
        }
        let bytes = session.verified()?;
        let working = self.working_for(&session.source, &bytes, &plan)?;
        let size = (working.image.width(), working.image.height());
        if size != ticket.key.source_size {
            return Err(ServiceError::Stale("skin.source_size"));
        }
        let srgb = lumicraft_io::to_srgb8(
            &working.image,
            lumicraft_io::AlphaHandling::FlattenOnLinearWhite,
        );
        let proxy = crate::person::downscale(&srgb);
        let proxy_bytes = u64::from(proxy.width)
            .checked_mul(u64::from(proxy.height))
            .and_then(|n| n.checked_mul(4))
            .ok_or(ServiceError::Budget("skin_proxy_overflow"))?;
        let proxy_lease = Arc::new(self.budget.try_acquire(BudgetKind::External, proxy_bytes)?);
        // FIX07 D2：局部边缘后处理的连通域统计与筛选表按代理尺寸列上界
        // （≤ 1 字节/代理像素），在供应者分配前预付，且与候选同寿。
        let post_bytes = (proxy_bytes / 4).max(64);
        let post_lease = Arc::new(self.budget.try_acquire(BudgetKind::External, post_bytes)?);
        let raw = match self.skin_provider() {
            Some(provider) => provider.analyze(&proxy, person.binding.coverage())?,
            None => VisionSkinProvider.analyze(&proxy, person.binding.coverage())?,
        };
        let rect = crate::person::map_rect(raw.rect, (proxy.width, proxy.height), size);
        if rect.x0 >= rect.x1 || rect.y0 >= rect.y1 {
            drop(proxy_lease);
            return Err(ServiceError::Fault("skin.invalid_rect"));
        }
        let bytes = u64::from(raw.width)
            .checked_mul(u64::from(raw.height))
            .and_then(|n| n.checked_mul(4))
            .ok_or(ServiceError::Budget("skin_result_overflow"))?;
        let result_lease = Arc::new(self.budget.try_acquire(BudgetKind::External, bytes)?);
        Ok((
            RawSkin {
                width: raw.width,
                height: raw.height,
                rect,
                samples: raw.samples,
                exclusion: raw.exclusion,
                fraction: raw.fraction,
            },
            vec![proxy_lease, post_lease, result_lease],
        ))
    }

    /// 显式确认当前皮肤候选：对象、引用与方案修订在同一条件事务落定。
    ///
    /// # Errors
    ///
    /// 候选代次失效、方案并发更新、参数／点非法或档库写失败。
    #[allow(clippy::too_many_lines, reason = "确认临界区按读、事务、发布三段展开")]
    pub fn confirm_skin(
        &self,
        params: SkinParams,
        strokes: Vec<SkinStroke>,
        spots: Vec<SkinSpot>,
    ) -> Result<SkinConfirmWire, ServiceError> {
        use std::time::{SystemTime, UNIX_EPOCH};

        static OBJECT_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        params
            .validate()
            .map_err(|_| ServiceError::Fault("skin.params"))?;
        let variant_id = self
            .variant_info()
            .map(|variant| variant.variant_id)
            .unwrap_or_default();
        let (candidate, key, binding, revision, document, versions, archive, expected, person_id) =
            {
                let state = lock(&self.state)?;
                let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
                if ledger.is_frozen() {
                    return Err(ServiceError::Stale("frozen"));
                }
                let slot = lock(&self.skin_slot)?;
                let candidate = slot
                    .candidate
                    .as_ref()
                    .filter(|set| {
                        set.ticket.generation == state.analysis.generation
                            && set.ticket.activation == state.activation_id
                            && set.key.identity()
                                == state.analysis.key.as_ref().map_or_else(
                                    String::new,
                                    lumicraft_core::AnalysisRequestKey::identity,
                                )
                    })
                    .cloned()
                    .ok_or(ServiceError::Stale("skin.candidates"))?;
                let person_id =
                    {
                        let document = ledger.confirmed();
                        let mut ids =
                            document.local_regions.iter().filter_map(|region| {
                                match &region.geometry {
                                    lumicraft_core::RegionGeometry::Person {
                                        object_id, ..
                                    } if region.enabled => Some(object_id.clone()),
                                    _ => None,
                                }
                            });
                        let id = ids
                            .next()
                            .ok_or(ServiceError::Fault("skin.person_missing"))?;
                        if ids.next().is_some() {
                            return Err(ServiceError::Fault("skin.person_multiple"));
                        }
                        id
                    };
                let archive = self
                    .archive_handle()
                    .ok_or(ServiceError::Fault("archive.detached"))?;
                let binding = state
                    .binding
                    .clone()
                    .ok_or(ServiceError::Fault("archive.detached"))?;
                let archived = archive
                    .variant_revision_token(
                        &binding,
                        (!variant_id.is_empty()).then_some(variant_id.as_str()),
                    )
                    .map_err(ServiceError::from)?;
                let expected = archived.map(|_| ledger.revision());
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
                    candidate,
                    slot.candidate
                        .as_ref()
                        .map_or_else(key_placeholder, |s| s.key.clone()),
                    binding,
                    ledger.revision(),
                    ledger.confirmed().clone(),
                    snapshot.versions.clone(),
                    archive,
                    expected,
                    person_id,
                )
            };
        let _ = key;
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let serial = OBJECT_SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let object_id = format!("skin-{nanos:016x}-{serial:x}");
        let mut document = document;
        document.skin = Some(SkinSlot {
            object_id: object_id.clone(),
            provider_version: candidate.key.provider_version.clone(),
            person_object_id: person_id.clone(),
            enabled: true,
            params,
            strokes,
            spots,
        });
        document.schema = document.effective_schema();
        let versions = versions.for_document(&document);
        let coverage = CoverageMap::new(
            candidate.key.clone(),
            candidate.raw.width,
            candidate.raw.height,
            candidate.raw.rect,
            candidate.raw.samples.clone().into(),
        )
        .map_err(|_| ServiceError::Fault("skin.invalid_result"))?;
        let reference = SkinMaskRef {
            object_id: object_id.clone(),
            schema: lumicraft_core::SKIN_MASK_SCHEMA_VERSION,
            source_hex: candidate.key.source_hex.clone(),
            develop_key: candidate.key.develop_key.clone(),
            source_size: candidate.key.source_size,
            rect: candidate.raw.rect,
            width: candidate.raw.width,
            height: candidate.raw.height,
            content_id: coverage.content_id().to_string(),
            mapping_version: lumicraft_core::SKIN_MAPPING_VERSION,
            result_version: result_version(),
            provider_version: candidate.key.provider_version.clone(),
            os_version: VisionSkinProvider::version(),
            person_object_id: person_id,
            person_content_id: candidate
                .key
                .provider_version
                .rsplit_once("content=")
                .map_or_else(String::new, |(_, value)| value.to_string()),
        };
        let stored =
            crate::archive::StoredSkinMask::new(reference, &coverage, &candidate.raw.exclusion);
        let saved = archive
            .save_skin_confirmation(
                &binding,
                (!variant_id.is_empty()).then_some(variant_id.as_str()),
                expected,
                revision + 1,
                &document,
                &versions,
                &stored,
            )
            .map_err(ServiceError::from)?;
        {
            let mut state = lock(&self.state)?;
            let ledger = state.ledger.as_mut().ok_or(ServiceError::NoSession)?;
            ledger.publish_exact(document.clone(), saved.revision, revision)?;
            state.revision = saved.revision;
            if let Some(variant) = state.variant.as_mut() {
                variant.variant_id.clone_from(&variant_id);
                variant.revision_token.clone_from(&saved.revision_token);
            }
            self.analysis_invalidate_locked(&mut state);
        }
        let snapshot = self.snapshot_of_confirmed()?;
        lock(&self.state)?.committed = Some(snapshot);
        lock(&self.skin_slot)?.candidate = None;
        self.sync_preview_generations();
        Ok(SkinConfirmWire {
            object_id,
            revision: saved.revision,
            document,
        })
    }
}

fn key_placeholder() -> AnalysisRequestKey {
    skin_request_key(
        &AnalysisRequestKey {
            source_hex: String::new(),
            develop_key: String::new(),
            source_size: (1, 1),
            result_type: SKIN_COVERAGE_RESULT_TYPE.to_string(),
            provider_version: String::new(),
            spec_version: ANALYSIS_SPEC_VERSION,
        },
        "",
    )
}

fn candidate_wire(set: &SkinCandidateSet, key: &AnalysisRequestKey) -> SkinDetectionWire {
    let excluded = set.raw.exclusion.iter().filter(|v| **v != 0).count();
    SkinDetectionWire {
        candidates: vec![SkinCandidateWire {
            handle: "skin-1".to_string(),
            x0: set.raw.rect.x0,
            y0: set.raw.rect.y0,
            x1: set.raw.rect.x1,
            y1: set.raw.rect.y1,
            coverage: set.raw.fraction,
            excluded_fraction: excluded as f32 / set.raw.exclusion.len().max(1) as f32,
        }],
        reason: String::new(),
        provider: key.provider_version.clone(),
        key: key.identity(),
    }
}

/// 按确切方案解析确认皮肤对象；缺附件或不匹配一律 fail closed。
///
/// # Errors
///
/// 档库不可用、对象缺失损坏、上游人物不符、点非法或预算不足。
pub(crate) fn resolve_skin_attachment(
    service: &EditorService,
    snapshot: &lumicraft_core::ImagingSnapshot,
    slot: Option<&SkinSlot>,
    person: Option<&crate::person::PersonAttachment>,
) -> Result<Option<crate::archive::SkinAttachment>, ServiceError> {
    let Some(slot) = slot else { return Ok(None) };
    if slot.neutral() {
        return Ok(None);
    }
    slot.params
        .validate()
        .map_err(|_| ServiceError::Fault("skin.params"))?;
    let person = person.ok_or(ServiceError::Fault("skin.person_missing"))?;
    if slot.person_object_id != person.binding.reference().object_id {
        return Err(ServiceError::Fault("skin.person_binding"));
    }
    let archive = service
        .archive_handle()
        .ok_or(ServiceError::Fault("archive.detached"))?;
    let expected = skin_request_key(person.binding.coverage().request(), &slot.provider_version);
    if expected.source_hex != snapshot.source.as_hex()
        || expected.develop_key != snapshot.develop_key()
    {
        return Err(ServiceError::Fault("skin.develop"));
    }
    let (mask, stored) = archive.resolve_skin_binding(&slot.object_id, &expected)?;
    if mask.reference().person_content_id != person.binding.reference().content_id {
        return Err(ServiceError::Fault("skin.person_content"));
    }
    // 编辑后的笔迹只用于派生执行视图，不改档库中的确认对象本体。
    let baked = lumicraft_core::bake_strokes(mask.coverage(), mask.exclusion(), &slot.strokes);
    let coverage = CoverageMap::new(
        mask.coverage().request().clone(),
        mask.coverage().width(),
        mask.coverage().height(),
        mask.coverage().rect(),
        baked,
    )
    .map_err(|_| ServiceError::Fault("skin.strokes"))?;
    let edited = SkinMask::new(mask.reference().clone(), coverage, mask.exclusion().into())
        .map_err(|_| ServiceError::Fault("skin.mask"))?;
    let binding = SkinBinding::new(
        edited,
        slot.params,
        slot.strokes.clone(),
        slot.spots.clone(),
    );
    for spot in &slot.spots {
        spot.validate(person.binding.reference().source_size)
            .map_err(|_| ServiceError::Fault("skin.spot_invalid"))?;
        let (dx, dy) = spot
            .donor
            .ok_or(ServiceError::Fault("skin.donor_missing"))?;
        // 与执行器共用 S 像素中心采样（含确认修边与保护）。不能把 S 坐标
        // 直接当成代理栅格索引，否则缩放代理上的有效点会采到别处。
        if lumicraft_core::skin::weight_at_pixel(&binding, spot.x as u32, spot.y as u32) <= 0.0
            || lumicraft_core::skin::weight_at_pixel(&binding, dx as u32, dy as u32) <= 0.0
        {
            return Err(ServiceError::Fault("skin.spot_outside_skin"));
        }
    }
    let lease = Arc::new(archive.skin_binding_lease(&stored, &service.budget)?);
    Ok(Some(crate::archive::SkinAttachment { binding, lease }))
}

impl EditorService {
    /// 确认后编辑精修槽：走现有手势事务，撤销／重开与其他编辑同源。
    ///
    /// # Errors
    /// 令牌过期、槽内容非法或档库冻结。
    pub fn apply_skin_slot(&self, slot: SkinSlot) -> Result<crate::CommitOutcome, ServiceError> {
        // 禁止让无法成像的点先进入已确认文档和自动保存队列。
        if !slot.spots.is_empty() {
            let snapshot = self.committed().ok_or(ServiceError::NotCommitted)?;
            let person = crate::person::resolve_person_attachment(self, &snapshot)?;
            resolve_skin_attachment(self, &snapshot, Some(&slot), person.as_ref())?;
        }
        let token = self.begin_gesture()?;
        self.draft_apply(token, &[crate::EditPatch::Skin(Some(slot))])?;
        self.draft_commit(token)
    }

    /// 停用精修：只移除当前方案槽，档库对象不删除，便于重开恢复。
    ///
    /// # Errors
    /// 冻结或令牌失效。
    pub fn disable_skin(&self) -> Result<crate::CommitOutcome, ServiceError> {
        let token = self.begin_gesture()?;
        self.draft_apply(token, &[crate::EditPatch::Skin(None)])?;
        self.draft_commit(token)
    }
}

/// 正式皮肤供应者的只读句柄；隔离测试可在它外面包一层捕获适配器。
#[must_use]
pub fn vision_provider() -> Arc<dyn SkinProvider> {
    Arc::new(VisionSkinProvider)
}
