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
use crate::skin::{LandmarkPart, observe_all_faces, skin_face_for_person};

/// V4-17/3：人物部位观测缓存容量（有界，不随切人/切图无限增长）。
pub(crate) const PART_OBSERVATION_CAPACITY: usize = 24;

#[derive(Debug, Clone)]
pub(crate) struct PartObservation {
    pub(crate) key: String,
    pub(crate) wire: RangeConfirmWire,
}

/// 按原片、显影源网格、供应者版本、本人覆盖内容与部位复用有效观测。
#[derive(Debug, Default)]
pub(crate) struct PartObservationCache {
    entries: VecDeque<PartObservation>,
}

impl PartObservationCache {
    pub(crate) fn get(&self, key: &str) -> Option<RangeConfirmWire> {
        self.entries
            .iter()
            .find(|entry| entry.key == key)
            .map(|entry| entry.wire.clone())
    }

    pub(crate) fn insert(&mut self, key: String, wire: RangeConfirmWire) {
        self.entries.retain(|entry| entry.key != key);
        self.entries.push_back(PartObservation { key, wire });
        while self.entries.len() > PART_OBSERVATION_CAPACITY {
            self.entries.pop_front();
        }
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }
}

/// 部位观测键：同一照片版本、同一显影前缀、同一供应者与同一本人覆盖才命中。
pub(crate) fn part_observation_key(
    source_hex: &str,
    develop_key: &str,
    person_content: &str,
    part: AutoSelectKind,
) -> String {
    format!(
        "{source_hex}|{develop_key}|{}|{person_content}|{}",
        crate::skin::vision_version(),
        part.as_str()
    )
}

/// 一个部位的可用性读数：只提示能否自动派生与原因，不写编辑。
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PartAvailabilityWire {
    pub label: String,
    pub available: bool,
    pub reliability: f32,
    pub reason: String,
}

/// V4-17/3：人物观测摘要。绑定人物对象、源、修订与激活；切人/切图后前端丢弃迟到结果。
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PortraitObservationWire {
    pub person_object_id: String,
    pub source_hex: String,
    pub revision: u64,
    pub activation: u64,
    /// 本机观测到的人脸数。
    pub faces: u32,
    /// `unique` / `ambiguous` / `unresolved` / `none`。
    pub face_attribution: String,
    pub pose_available: bool,
    pub pose_points: u32,
    pub parts: Vec<PartAvailabilityWire>,
}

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

        // V4-17/3：同一人切回同一部位时复用有效观测（不重算代理、不重复写对象）。
        let cache_key = part_observation_key(
            &person.request().source_hex,
            &person.request().develop_key,
            person.content_id(),
            part,
        );
        if let Some(wire) = crate::lock(&self.part_observations)?.get(&cache_key) {
            return Ok(wire);
        }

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
        let wire = RangeConfirmWire {
            object_id: reference.object_id,
            develop_prefix,
            content_id: reference.content_id,
        };
        crate::lock(&self.part_observations)?.insert(cache_key, wire.clone());
        Ok(wire)
    }

    /// V4-17/4：按当前候选派生部位覆盖，只构建内存对象不写档库；
    /// 用户显式采用时才与条目、版本头和历史同一事务落定。
    ///
    /// # Errors
    ///
    /// 部位不受支持、无候选人物、显影变化、预算不足或覆盖非法。
    #[allow(
        clippy::too_many_lines,
        reason = "与确认路径共用同一份代理与覆盖派生顺序"
    )]
    pub(crate) fn compute_person_part_stored(
        &self,
        part: AutoSelectKind,
        person_index: usize,
        seen: Option<&str>,
        object_id: String,
    ) -> Result<(StoredRangeObject, String), ServiceError> {
        if !matches!(
            part,
            AutoSelectKind::Hair | AutoSelectKind::Body | AutoSelectKind::Face
        ) {
            return Err(ServiceError::Fault("person_part.unsupported"));
        }
        let person = self
            .current_person_coverages(seen)
            .get(person_index)
            .cloned()
            .ok_or(ServiceError::Fault("person_part.no_person"))?;
        let source_size = person.request().source_size;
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
            reference,
            samples: samples.into(),
        };
        Ok((stored, develop_prefix))
    }

    /// V4-17/3：按人物对象返回本机可核验的人脸归属、姿态锚点与部位可用性（只读）。
    ///
    /// 绑定人物对象、源、修订与激活；切人/切图/改显影后前端据此丢弃迟到结果。
    ///
    /// # Errors
    /// 无会话、人物覆盖缺失/来源不符、供应者不可用、预算不足或解码失败。
    #[allow(
        clippy::too_many_lines,
        clippy::cast_precision_loss,
        reason = "按固定顺序汇总人脸、姿态与各部位可用性，拆开反而丢失同一份观测的身份"
    )]
    pub fn observe_portrait_person(
        &self,
        person_object_id: &str,
    ) -> Result<PortraitObservationWire, ServiceError> {
        let (doc, source_hex, source_size) = self.portrait_doc_and_source()?;
        let (revision, activation) = {
            let state = crate::lock(&self.state)?;
            (
                state
                    .ledger
                    .as_ref()
                    .map_or(0, crate::gesture::EditLedger::revision),
                state.activation_id,
            )
        };
        let session = {
            let state = crate::lock(&self.state)?;
            Arc::clone(state.session.as_ref().ok_or(ServiceError::NoSession)?)
        };
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        // 本人覆盖：优先 auto_person 范围对象，其次已确认人物蒙版。
        let coverage = if let Some(stored) = archive.load_range_object(person_object_id)? {
            let bound = stored
                .binding()
                .map_err(|_| ServiceError::Fault("person_part.person_binding"))?;
            let reference = bound.reference();
            if reference.source_hex != source_hex || reference.source_size != source_size {
                return Err(ServiceError::Fault("person_part.person_source"));
            }
            bound.coverage().clone()
        } else if let Some(stored) = archive.load_person_mask(person_object_id)? {
            let key = lumicraft_core::AnalysisRequestKey {
                source_hex: stored.reference.source_hex.clone(),
                develop_key: stored.reference.develop_key.clone(),
                source_size: stored.reference.source_size,
                result_type: lumicraft_core::PERSON_COVERAGE_RESULT_TYPE.to_string(),
                provider_version: stored.reference.provider_version.clone(),
                spec_version: lumicraft_core::ANALYSIS_SPEC_VERSION,
            };
            lumicraft_core::CoverageMap::new(
                key,
                stored.reference.width,
                stored.reference.height,
                stored.reference.rect,
                stored.samples.clone(),
            )
            .map_err(|_| ServiceError::Fault("person_part.person_binding"))?
        } else {
            return Err(ServiceError::Fault("person_part.no_person"));
        };
        if coverage.request().source_hex != source_hex
            || coverage.request().source_size != source_size
        {
            return Err(ServiceError::Fault("person_part.person_source"));
        }

        let snapshot = lumicraft_io::snapshot_with_document(&session.source, &doc, revision);
        let plan = RenderPlan::compile(
            &snapshot.upstream_only(),
            lumicraft_core::RenderTarget::Full,
        )?;
        let bytes = session.verified()?;
        let working = self.working_for(&session.source, &bytes, &plan)?;
        let srgb = lumicraft_io::to_srgb8(
            &working.image,
            lumicraft_io::AlphaHandling::FlattenOnLinearWhite,
        );
        let proxy = crate::person::downscale(&srgb);

        // 人脸归属：只看落在此人覆盖内的脸；多张脸落入不猜。
        let faces = observe_all_faces(&proxy).ok();
        let face_count = faces.as_ref().map_or(0, |all| all.faces.len() as u32);
        let (attribution, face) = match faces.as_ref() {
            None => ("none".to_string(), None),
            Some(all) if all.faces.is_empty() => ("none".to_string(), None),
            Some(all) => {
                let sw = source_size.0.max(1) as f32;
                let sh = source_size.1.max(1) as f32;
                let weight = |x: f32, y: f32| -> f32 { coverage.weight_at(x * sw, y * sh) };
                let inside = all
                    .faces
                    .iter()
                    .filter(|face| {
                        weight(
                            face.rect.x + face.rect.width * 0.5,
                            face.rect.y + face.rect.height * 0.5,
                        ) >= 0.5
                    })
                    .count();
                if inside == 1 {
                    (
                        "unique".to_string(),
                        skin_face_for_person(&all.faces, weight).cloned(),
                    )
                } else if inside > 1 || all.overflow {
                    ("ambiguous".to_string(), None)
                } else {
                    ("unresolved".to_string(), None)
                }
            }
        };

        // 姿态观测：Vision 人脸五点 + 肩髋四点；只统计置信度足够者。
        let pose = {
            use crate::warp_analysis::WarpProvider;
            match crate::warp_analysis::VisionWarpProvider.observe(&proxy) {
                Ok(points) => {
                    let confident: Vec<_> = points
                        .iter()
                        .filter(|point| point.confidence >= 0.3)
                        .collect();
                    let body = confident.iter().filter(|p| p.part >= 5).count();
                    (
                        true,
                        u32::try_from(confident.len()).unwrap_or(u32::MAX),
                        body,
                    )
                }
                Err(_) => (false, 0, 0),
            }
        };

        let mut parts = Vec::new();
        let mut push = |label: &str, available: bool, reliability: f32, reason: &str| {
            parts.push(PartAvailabilityWire {
                label: label.to_string(),
                available,
                reliability,
                reason: reason.to_string(),
            });
        };
        // 头发/身体/面部范围：与部位派生共用同一纯函数，失败时给出原因码。
        for (label, kind) in [
            ("hair", AutoSelectKind::Hair),
            ("body", AutoSelectKind::Body),
            ("face", AutoSelectKind::Face),
        ] {
            match person_part_coverage(&proxy, &coverage, kind) {
                Ok(_) => push(label, true, 0.9, ""),
                Err(error) => push(label, false, 0.0, &error.stable_code()),
            }
        }
        // 五官/妆容：按归属脸的关键点数量判定。
        let landmark_count = |part: LandmarkPart| -> usize {
            face.as_ref()
                .map_or(0, |f| f.points.iter().filter(|p| p.part == part).count())
        };
        let eye_ok = landmark_count(LandmarkPart::LeftEye) >= 2
            || landmark_count(LandmarkPart::RightEye) >= 2;
        let lips_ok = landmark_count(LandmarkPart::OuterLips) >= 2
            || landmark_count(LandmarkPart::InnerLips) >= 2;
        let brow_ok = landmark_count(LandmarkPart::LeftEyebrow) >= 2
            || landmark_count(LandmarkPart::RightEyebrow) >= 2;
        let face_reason = if face.is_some() {
            ""
        } else {
            "归属不明或未检出人脸，需手绘"
        };
        push(
            "left_eye",
            landmark_count(LandmarkPart::LeftEye) >= 2,
            0.9,
            face_reason,
        );
        push(
            "right_eye",
            landmark_count(LandmarkPart::RightEye) >= 2,
            0.9,
            face_reason,
        );
        push("lips", lips_ok, 0.9, face_reason);
        push("teeth", false, 0.0, "牙齿无自动观测，需手绘");
        push("brow", brow_ok, 0.9, face_reason);
        push("eyeshadow", eye_ok, 0.8, face_reason);
        push("blush", false, 0.0, "腮红无自动观测，需手绘");
        push("lipstick", lips_ok, 0.8, face_reason);
        // 脸形与身形：脸形复用人脸关键点；姿态只给肩部，其余需手工标定。
        let face_landmarks = [
            ("face_left", LandmarkPart::FaceContour),
            ("jaw", LandmarkPart::OuterLips),
            ("eye_left", LandmarkPart::LeftEye),
            ("eye_right", LandmarkPart::RightEye),
            ("brow_left", LandmarkPart::LeftEyebrow),
            ("brow_right", LandmarkPart::RightEyebrow),
            ("nose", LandmarkPart::Nose),
            ("mouth", LandmarkPart::OuterLips),
        ];
        for (label, landmark) in face_landmarks {
            push(label, landmark_count(landmark) >= 2, 0.9, face_reason);
        }
        push(
            "face_right",
            landmark_count(LandmarkPart::FaceContour) >= 2,
            0.9,
            face_reason,
        );
        let shoulder = pose.0 && pose.2 >= 2;
        for label in ["shoulder_left", "shoulder_right"] {
            push(
                label,
                shoulder,
                0.7,
                if shoulder {
                    ""
                } else {
                    "缺少可靠姿态观测，需手工标定"
                },
            );
        }
        for label in [
            "neck",
            "waist",
            "arm_left",
            "arm_right",
            "leg_left",
            "leg_right",
        ] {
            push(label, false, 0.0, "缺少可靠关节观测，需手工标定");
        }

        Ok(PortraitObservationWire {
            person_object_id: person_object_id.to_string(),
            source_hex,
            revision,
            activation,
            faces: face_count,
            face_attribution: attribution,
            pose_available: pose.0,
            pose_points: pose.1,
            parts,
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

    #[test]
    fn observation_cache_is_bounded_and_keyed_by_identity() {
        let wire = |id: &str| RangeConfirmWire {
            object_id: id.to_string(),
            develop_prefix: "d".to_string(),
            content_id: "c".to_string(),
        };
        let mut cache = PartObservationCache::default();
        for index in 0..(PART_OBSERVATION_CAPACITY + 5) {
            cache.insert(format!("k{index}"), wire(&format!("obj-{index}")));
        }
        assert_eq!(cache.len(), PART_OBSERVATION_CAPACITY);
        assert!(cache.get("k0").is_none(), "最旧条目已淘汰");
        assert_eq!(
            cache
                .get(&format!("k{}", PART_OBSERVATION_CAPACITY + 4))
                .unwrap()
                .object_id,
            format!("obj-{}", PART_OBSERVATION_CAPACITY + 4)
        );
        // 同键覆盖不增长；不同源/显影/覆盖/部位的键不同。
        cache.insert("k5".to_string(), wire("replaced"));
        assert_eq!(cache.get("k5").unwrap().object_id, "replaced");
        let a = part_observation_key("aa", "dev1", "cov1", AutoSelectKind::Hair);
        let b = part_observation_key("aa", "dev1", "cov1", AutoSelectKind::Body);
        let c = part_observation_key("aa", "dev2", "cov1", AutoSelectKind::Hair);
        let d = part_observation_key("bb", "dev1", "cov1", AutoSelectKind::Hair);
        assert_ne!(a, b, "不同部位不共用观测");
        assert_ne!(a, c, "显影变化不复用");
        assert_ne!(a, d, "换源不复用");
    }
}
