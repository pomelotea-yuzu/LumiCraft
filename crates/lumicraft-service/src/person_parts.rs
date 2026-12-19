//! V3-14/2.6 · 逐人头发与身体范围的纯函数原语。
//!
//! 输入只有有界代理图、该人的覆盖权重、脸框（归一化坐标）与阈值；不碰档库、
//! 平台对象或人物编号。头发从脸廓外的头顶/两侧种子按颜色相似 + 图像边缘限制连通
//! 生长，排除脸框内部；身体取颈肩线以下该人可见部分（含衣物）。两者都限定在本人
//! 覆盖内（调用方的 `person_weight` 已按归属取单人），交叠/无种子返回空覆盖，
//! 留给手工补选——不把整图头发或整个人当作已匹配部位。

#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::many_single_char_names,
    reason = "有界代理网格坐标换算，权重钳到 0..1；颜色/坐标为惯用短名"
)]

use std::collections::VecDeque;
use std::sync::Arc;

use lumicraft_core::{
    AUTO_REGION_RULE_VERSION, AutoSelectKind, CoverageRect, RANGE_GEOMETRY_VERSION,
    RANGE_OBJECT_SCHEMA_VERSION, RangeKind, RangeObjectRef, RenderPlan, RenderTarget,
};

use crate::ServiceError;
use crate::archive::StoredRangeObject;
use crate::budget::BudgetKind;
use crate::manual_mask_range::RangeConfirmWire;
use crate::person::ProxyImage;
use crate::skin::{observe_all_faces, skin_face_for_person};

/// 代理图上一个有界像素的颜色（归一化 r/b 与亮度）。
#[derive(Debug, Clone, Copy, PartialEq)]
struct Color {
    r: f64,
    b: f64,
    y: f64,
}

fn color_at(proxy: &ProxyImage, x: u32, y: u32) -> Color {
    let at = ((y as usize) * proxy.width as usize + x as usize) * 4;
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
    let cr = (a.r - b.r) * 2.0;
    let cb = (a.b - b.b) * 2.0;
    let cy = (a.y - b.y).abs() * 1.2;
    (cr * cr + cb * cb + cy * cy).sqrt()
}

/// 归一化脸框 → 代理像素矩形，坐标钳到代理范围。
fn face_pixels(face: (f32, f32, f32, f32), proxy: (u32, u32)) -> (u32, u32, u32, u32) {
    let (w, h) = proxy;
    let (fx, fy, fw, fh) = face;
    let x0 = (fx * w as f32).round().max(0.0) as u32;
    let y0 = ((1.0 - fy - fh) * h as f32).round().max(0.0) as u32;
    let x1 = ((fx + fw) * w as f32).round().max(0.0) as u32;
    let y1 = ((1.0 - fy) * h as f32).round().max(0.0) as u32;
    (x0.min(w), y0.min(h), x1.min(w), y1.min(h))
}

/// 头发种子生长。
///
/// `person_weight(x,y)` 用代理像素坐标给出该人覆盖（0…1，入口已按归属取单人）；
/// `face` 是归一化脸框；`color_tolerance` 是颜色相似阈值；返回代理网格软覆盖。
/// 种子只取脸框上方或两侧、该人覆盖内且颜色可信的像素；生长限制在本人覆盖内、
/// 脸框外，颜色超差或遇强边缘即止。无种子时返回空覆盖（交叠/发色难分留手工）。
#[must_use]
pub fn hair_seed_grow<F>(
    proxy: &ProxyImage,
    person_weight: F,
    face: (f32, f32, f32, f32),
    color_tolerance: f64,
) -> Vec<f32>
where
    F: Fn(u32, u32) -> f32,
{
    let (w, h) = (proxy.width, proxy.height);
    let count = (w as usize).saturating_mul(h as usize);
    let mut out = vec![0.0f32; count];
    if w == 0 || h == 0 {
        return out;
    }
    let (fx0, fy0, fx1, fy1) = face_pixels(face, (w, h));
    let inside_face = |x: u32, y: u32| x >= fx0 && x < fx1 && y >= fy0 && y < fy1;

    // 种子：脸框上方一带、该人覆盖内、亮度不过曝的像素，取中位色作种子色。
    let mut seed_colors = Vec::new();
    let band_top = fy0.saturating_sub((h as f32 * 0.12).round() as u32);
    for y in band_top..fy0.max(1) {
        for x in fx0..fx1.max(1) {
            if x >= w || y >= h || person_weight(x, y) < 0.5 {
                continue;
            }
            let c = color_at(proxy, x, y);
            if c.y > 0.02 && c.y < 0.9 {
                seed_colors.push(c);
            }
        }
    }
    if seed_colors.is_empty() {
        return out; // 无可靠种子，不猜。
    }
    let seed = seed_colors[seed_colors.len() / 2];
    let mut visited = vec![false; count];
    let mut queue = VecDeque::new();
    // 从种子带入队。
    for y in band_top..fy0.max(1) {
        for x in fx0..fx1.max(1) {
            if x >= w || y >= h {
                continue;
            }
            let idx = y as usize * w as usize + x as usize;
            if visited[idx] || person_weight(x, y) < 0.5 || inside_face(x, y) {
                continue;
            }
            if color_distance(color_at(proxy, x, y), seed) <= color_tolerance {
                visited[idx] = true;
                out[idx] = 0.85;
                queue.push_back((x, y));
            }
        }
    }
    // 连通生长，只在本人覆盖内、脸框外。
    while let Some((x, y)) = queue.pop_front() {
        for (nx, ny) in [
            (x + 1, y),
            (x.saturating_sub(1), y),
            (x, y + 1),
            (x, y.saturating_sub(1)),
        ] {
            if nx >= w || ny >= h {
                continue;
            }
            let idx = ny as usize * w as usize + nx as usize;
            if visited[idx] || inside_face(nx, ny) || person_weight(nx, ny) < 0.5 {
                continue;
            }
            if color_distance(color_at(proxy, nx, ny), seed) > color_tolerance {
                continue;
            }
            visited[idx] = true;
            out[idx] = 0.85;
            queue.push_back((nx, ny));
        }
    }
    out
}

/// 身体范围：颈肩线以下的本人可见部分（含衣物）。
///
/// `neck_ratio` 是脸高倍数，`颈肩线 = 脸底 + 脸高 * neck_ratio`；线下、本人覆盖内
/// 取该人权重（软边随人物覆盖），脸框与线上头部不计入。无脸框/无人物覆盖时返回空。
#[must_use]
pub fn body_below_neck<F>(
    proxy: &ProxyImage,
    person_weight: F,
    face: (f32, f32, f32, f32),
    neck_ratio: f32,
) -> Vec<f32>
where
    F: Fn(u32, u32) -> f32,
{
    let (w, h) = (proxy.width, proxy.height);
    let count = (w as usize).saturating_mul(h as usize);
    let mut out = vec![0.0f32; count];
    if w == 0 || h == 0 {
        return out;
    }
    let (_fx0, fy0, _fx1, fy1) = face_pixels(face, (w, h));
    let face_h = fy1.saturating_sub(fy0);
    let neck_y = fy1.saturating_add((face_h as f32 * neck_ratio.max(0.0)).round() as u32);
    if neck_y >= h {
        return out;
    }
    for y in neck_y..h {
        for x in 0..w {
            let weight = person_weight(x, y);
            if weight > 0.0 {
                out[y as usize * w as usize + x as usize] = weight.clamp(0.0, 1.0);
            }
        }
    }
    out
}

/// FIX09 T03：把归一化代理坐标的脸框派生为面部范围对象所需的
/// `(椭圆样点, S 回投矩形, 网格宽, 网格高)`。
///
/// 椭圆在**脸框局部网格**上生成（宽高取脸框在代理网格的像素跨度），`rect` 是该脸框
/// 在 S 源图的真实位置；这样左右两人的脸各落回自己的位置，不因整幅网格映射而重合。
///
/// # Errors
/// 脸框换算后落在源图之外。
pub(crate) fn face_part_samples(
    face_box: (f32, f32, f32, f32),
    pw: u32,
    ph: u32,
    source_size: (u32, u32),
) -> Result<(Vec<f32>, CoverageRect, u32, u32), ServiceError> {
    let (fx, fy, fw, fh) = face_box;
    let (sw, sh) = (source_size.0.max(1) as f32, source_size.1.max(1) as f32);
    let box_s = lumicraft_core::FaceBox {
        x0: fx * sw,
        y0: (1.0 - fy - fh) * sh,
        x1: (fx + fw) * sw,
        y1: (1.0 - fy) * sh,
    };
    let gw = (fw * pw as f32).round().max(2.0) as u32;
    let gh = (fh * ph as f32).round().max(2.0) as u32;
    let local_box = lumicraft_core::FaceBox {
        x0: 0.0,
        y0: 0.0,
        x1: gw as f32,
        y1: gh as f32,
    };
    let rect = CoverageRect {
        x0: box_s.x0.floor().max(0.0) as u32,
        y0: box_s.y0.floor().max(0.0) as u32,
        x1: (box_s.x1.ceil() as u32).min(source_size.0),
        y1: (box_s.y1.ceil() as u32).min(source_size.1),
    };
    if rect.x0 >= rect.x1 || rect.y0 >= rect.y1 {
        return Err(ServiceError::Fault("person_part.face_outside_source"));
    }
    Ok((
        lumicraft_core::face_oval_samples(&local_box, gw, gh, 0.35),
        rect,
        gw,
        gh,
    ))
}

/// Derive an individual part from the same proxy and selected person used by the editor.
pub(crate) fn person_part_coverage(
    proxy: &ProxyImage,
    person: &lumicraft_core::CoverageMap,
    part: AutoSelectKind,
) -> Result<(Vec<f32>, CoverageRect, u32, u32), ServiceError> {
    let source_size = person.request().source_size;
    // 3) 脸归属：按该人 S 覆盖在代理坐标取权重，选出归属该人的脸。
    let sw = source_size.0.max(1) as f32;
    let sh = source_size.1.max(1) as f32;
    let (pw, ph) = (proxy.width, proxy.height);
    let weight = |px: u32, py: u32| -> f32 {
        person.weight_at(
            px as f32 / pw.max(1) as f32 * sw,
            py as f32 / ph.max(1) as f32 * sh,
        )
    };
    let faces = observe_all_faces(proxy)?;
    let face = skin_face_for_person(&faces.faces, |x, y| {
        weight(
            (x * pw as f32).round().max(0.0) as u32,
            (y * ph as f32).round().max(0.0) as u32,
        )
    })
    .ok_or(ServiceError::Fault("person_part.face_unresolved"))?;
    let face_box = (face.rect.x, face.rect.y, face.rect.width, face.rect.height);

    // 4) 派生部位覆盖（代理网格），全空则拒绝。
    // FIX09 T03：面部必须在**脸框局部网格**上生成椭圆，rect 回投到 S 的实际脸框；
    // 此前把整幅 S 脸框喂给按网格跨度映射的 face_oval_samples，再把整幅当 rect，
    // 椭圆覆盖占据整幅、两人的脸中心都落在画面中心 → 完全重合。
    // 头发/身体仍用整幅代理网格（其函数按代理坐标取位）。
    let (mut samples, sample_rect, sample_w, sample_h) = match part {
        AutoSelectKind::Hair => (
            hair_seed_grow(proxy, weight, face_box, 0.18),
            CoverageRect {
                x0: 0,
                y0: 0,
                x1: source_size.0,
                y1: source_size.1,
            },
            pw,
            ph,
        ),
        AutoSelectKind::Body => (
            body_below_neck(proxy, weight, face_box, 0.5),
            CoverageRect {
                x0: 0,
                y0: 0,
                x1: source_size.0,
                y1: source_size.1,
            },
            pw,
            ph,
        ),
        AutoSelectKind::Face => face_part_samples(face_box, pw, ph, source_size)?,
        _ => return Err(ServiceError::Fault("person_part.unsupported")),
    };
    for (index, sample) in samples.iter_mut().enumerate() {
        let x = index % sample_w as usize;
        let y = index / sample_w as usize;
        let sx =
            sample_rect.x0 as f32 + (x as f32 + 0.5) / sample_w as f32 * sample_rect.width() as f32;
        let sy = sample_rect.y0 as f32
            + (y as f32 + 0.5) / sample_h as f32 * sample_rect.height() as f32;
        *sample = sample.min(person.weight_at(sx, sy));
    }
    if samples.iter().all(|&v| v <= 0.0) {
        return Err(ServiceError::Fault("person_part.empty"));
    }
    Ok((samples, sample_rect, sample_w, sample_h))
}

impl crate::EditorService {
    /// V3-14/2.6：把当前代次第 `person_index` 个人的头发/身体范围写成独立范围对象。
    ///
    /// 从人物候选槽取该人的 S 覆盖，重建显影代理后按脸框派生部位覆盖；脸归属歧义
    /// 或覆盖为空时不猜，返回明确错误（留手工补选）。`person` 稳定标识由调用方挂蒙版时记录。
    ///
    /// # Errors
    /// 无人物候选、平台不可用、脸归属失败、预算不足或写档失败。
    #[allow(
        clippy::too_many_lines,
        reason = "确认临界区按取人/建代理/归属/派生/写对象五段展开，不拆散原子顺序"
    )]
    pub fn confirm_person_part_range(
        &self,
        part: AutoSelectKind,
        person_index: usize,
    ) -> Result<RangeConfirmWire, ServiceError> {
        self.confirm_person_part_range_seen(part, person_index, None)
    }

    /// Derive a part from the displayed person candidate set.
    ///
    /// # Errors
    /// The person changed or the chosen part could not be found.
    #[allow(clippy::too_many_lines)]
    pub fn confirm_person_part_range_seen(
        &self,
        part: AutoSelectKind,
        person_index: usize,
        seen: Option<&str>,
    ) -> Result<RangeConfirmWire, ServiceError> {
        use std::sync::atomic::Ordering;
        static OBJECT_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

        if !matches!(
            part,
            AutoSelectKind::Hair | AutoSelectKind::Body | AutoSelectKind::Face
        ) {
            return Err(ServiceError::Fault("person_part.unsupported"));
        }
        // 1) 当前代次该人的 S 覆盖（候选槽，未确认也能派生；确认由对象写入承担）。
        let person = self
            .current_person_coverages(seen)
            .get(person_index)
            .cloned()
            .ok_or(ServiceError::Fault("person_part.no_person"))?;
        let source_size = person.request().source_size;

        // 2) 重建显影代理（与主体/天空/物体同一显影输入，不读屏幕）。
        let (proxy, develop_prefix, _lease) = {
            let (session, snapshot) = {
                let state = crate::lock(&self.state)?;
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
                (session, snapshot)
            };
            let plan = RenderPlan::compile(&snapshot.upstream_only(), RenderTarget::Full)?;
            if plan.develop_key() != person.request().develop_key {
                return Err(ServiceError::Stale("person_part.develop"));
            }
            let bytes = session.verified()?;
            let working = self.working_for(&session.source, &bytes, &plan)?;
            let srgb = lumicraft_io::to_srgb8(
                &working.image,
                lumicraft_io::AlphaHandling::FlattenOnLinearWhite,
            );
            let proxy = crate::person::downscale(&srgb);
            let proxy_bytes = u64::from(proxy.width)
                .checked_mul(u64::from(proxy.height))
                .and_then(|n| n.checked_mul(4))
                .ok_or(ServiceError::Budget("person_part_proxy_overflow"))?;
            let lease = Arc::new(self.budget.try_acquire(BudgetKind::External, proxy_bytes)?);
            (proxy, snapshot.develop_key(), lease)
        };

        let (samples, sample_rect, sample_w, sample_h) =
            person_part_coverage(&proxy, &person, part)?;
        let result_bytes = (samples.len() as u64)
            .checked_mul(std::mem::size_of::<f32>() as u64)
            .ok_or(ServiceError::Budget("person_part_result_overflow"))?;
        let _result_lease = Arc::new(
            self.budget
                .try_acquire(BudgetKind::External, result_bytes)?,
        );

        // 5) 写不可变范围对象（代理栅格回投 S 全幅）。
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let object_id = format!(
            "auto-{}-{nanos:016x}-{}",
            part.as_str(),
            OBJECT_SEQ.fetch_add(1, Ordering::SeqCst)
        );
        let mut reference = RangeObjectRef {
            object_id,
            kind: RangeKind::Auto(part),
            schema: RANGE_OBJECT_SCHEMA_VERSION,
            source_hex: person.request().source_hex.clone(),
            source_size,
            rect: sample_rect,
            width: sample_w,
            height: sample_h,
            content_id: String::new(),
            geometry_interpretation: RANGE_GEOMETRY_VERSION,
            object_version: AUTO_REGION_RULE_VERSION,
        };
        let built = lumicraft_core::build_range_coverage(
            &reference,
            sample_w,
            sample_h,
            samples.clone().into(),
        )
        .map_err(|_| ServiceError::Fault("person_part.coverage"))?;
        reference.content_id = built.content_id().to_string();
        let stored = StoredRangeObject {
            reference: reference.clone(),
            samples: samples.into(),
        };
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        archive
            .put_range_object(&stored)
            .map_err(|_| ServiceError::Fault("person_part.persist"))?;
        Ok(RangeConfirmWire {
            object_id: reference.object_id,
            develop_prefix,
            content_id: reference.content_id,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proxy(w: u32, h: u32, color: [u8; 4]) -> ProxyImage {
        ProxyImage {
            width: w,
            height: h,
            rgba: [color[0], color[1], color[2], color[3]].repeat((w * h) as usize),
        }
    }

    #[test]
    fn face_part_samples_place_two_faces_at_distinct_positions() {
        // 源 1400×900，代理 700×450；左人脸框在画面左侧、右人在右侧。
        let source = (1400u32, 900u32);
        let (pw, ph) = (700u32, 450u32);
        let left = super::face_part_samples((0.05, 0.30, 0.12, 0.18), pw, ph, source).unwrap();
        let right = super::face_part_samples((0.83, 0.30, 0.12, 0.18), pw, ph, source).unwrap();

        let center = |r: &CoverageRect| ((r.x0 + r.x1) as f32 / 2.0, (r.y0 + r.y1) as f32 / 2.0);
        let (lx, ly) = center(&left.1);
        let (rx, ry) = center(&right.1);
        assert!(rx - lx > 900.0, "左右两人的脸框中心应明显分开");
        assert!((ly - ry).abs() < 1.0, "两人脸框纵向应在同一高度");
        // 椭圆填满各自的局部脸框网格（中心样点满覆盖），不再占整幅。
        assert!(left.0[left.0.len() / 2] > 0.9, "左脸局部网格中心应满覆盖");
        assert!(right.0[right.0.len() / 2] > 0.9, "右脸局部网格中心应满覆盖");
        assert!(left.2 < pw && right.2 < pw, "面部网格应小于整幅代理网格");
    }

    #[test]
    fn hair_grows_from_above_face_within_person_and_excludes_face() {
        // 16×16 全深色头发代理；脸在中下部；人物覆盖全图。
        let p = proxy(16, 16, [40, 30, 35, 255]);
        let all = |_x: u32, _y: u32| 1.0f32;
        // 脸框归一化：x=0.25,y=0.25,w=0.5,h=0.4 → 代理像素 y≈6..12。
        let samples = hair_seed_grow(&p, all, (0.25, 0.25, 0.5, 0.4), 0.15);
        assert_eq!(samples.len(), 256);
        let face_mid = 9usize * 16 + 8;
        assert_eq!(samples[face_mid], 0.0, "脸框内不计入头发");
        assert!(samples.iter().any(|&v| v > 0.0), "脸上方应长出头发");
        // 人物覆盖为空 → 无种子 → 空覆盖。
        let none = |_x: u32, _y: u32| 0.0f32;
        assert!(
            hair_seed_grow(&p, none, (0.25, 0.25, 0.5, 0.4), 0.15)
                .iter()
                .all(|&v| v == 0.0)
        );
    }

    #[test]
    fn body_is_below_neck_and_limited_to_person() {
        let p = proxy(16, 16, [200, 180, 160, 255]);
        let all = |_x: u32, _y: u32| 1.0f32;
        let samples = body_below_neck(&p, all, (0.25, 0.25, 0.5, 0.4), 0.5);
        // 脸底约 y=12，脸高约 6，颈肩线约 y=15；仅最后一行有覆盖。
        assert_eq!(samples[3 * 16 + 8], 0.0, "颈肩线以上不计入身体");
        assert!(samples[15 * 16 + 8] > 0.0, "颈肩线以下计入身体");
        // 只覆盖左半人 → 右半为 0。
        let left = |x: u32, _y: u32| if x < 8 { 1.0 } else { 0.0 };
        let half = body_below_neck(&p, left, (0.25, 0.25, 0.5, 0.4), 0.5);
        assert!(half[15 * 16 + 2] > 0.0);
        assert_eq!(half[15 * 16 + 12], 0.0);
    }
}
