//! V4-17/10 · 脸形与身形部位的作用区、标定、支撑、恢复与保护。
//!
//! 形变部位沿用共用人物选择的本人边界：标定几何（起点/终点/中心/边界半宽）在
//! 源网格 `S`，支撑覆盖默认取「本人边界 ×（1−邻人交叠）」并平滑过渡到人物边缘；
//! 保护、排除与恢复独立保存，核心成像按同一口径相乘。标定与参数调整先核对过渡
//! 空间与局部折叠风险，不通过时不写文档、保留此前编辑。

#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    reason = "覆盖采样与折叠核对按有界源网格换算，权重钳到 0..1"
)]

use lumicraft_core::{
    BodyPart, BodyPartKind, BrushStroke, EditDocument, PartGeometry, PartParams, Point,
    REFINE_MAX_ENTRIES, REFINE_MAX_PARTS, RefineSegment, ShapingEntry, part_geometry_weight,
};
use serde::{Deserialize, Serialize};

use crate::archive::Archive;
use crate::mask_overlay::{
    MaskOverlay, MaskOverlayView, MaskOverlayViewSpec, cover_dimensions, cover_samples,
    coverage_overlay, frame_geometry_of, render_view_overlay,
};
use crate::portrait_coverage::{
    EffectiveCovers, load_neighbors, load_person_boundary, load_range_cover, optional_cover,
};
use crate::{EditorService, ServiceError};

/// 标定请求：两点落在源网格；`entry_id` 为空时按 `person_object_id` 补建条目。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ShapingCalibrateRequest {
    #[serde(default)]
    pub entry_id: String,
    #[serde(default)]
    pub person_object_id: String,
    pub part_id: String,
    /// 固定端/起点（源网格）。
    pub start: [f64; 2],
    /// 移动端/终点（源网格）。
    pub end: [f64; 2],
    #[serde(default)]
    pub boundary: Option<f64>,
    #[serde(default)]
    pub inner: Option<f64>,
    #[serde(default)]
    pub outer: Option<f64>,
}

/// 参数调整请求：只改给出的字段，其余保留。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ShapingPartAdjust {
    #[serde(default)]
    pub amount: Option<f64>,
    #[serde(default)]
    pub boundary: Option<f64>,
    #[serde(default)]
    pub inner: Option<f64>,
    #[serde(default)]
    pub outer: Option<f64>,
    #[serde(default)]
    pub restore: Option<f64>,
    #[serde(default)]
    pub axis: Option<[f64; 2]>,
}

/// 部位标定几何的只读读数。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ShapingGeometryWire {
    pub start: [f64; 2],
    pub end: [f64; 2],
    pub center: [f64; 2],
    pub boundary: f64,
}

/// 部位当前状态：标定、参数、支撑/保护/排除引用与固定端。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ShapingPartWire {
    pub entry_id: String,
    pub part_id: String,
    pub kind: String,
    pub side: String,
    pub enabled: bool,
    pub geometry: Option<ShapingGeometryWire>,
    pub amount: f64,
    pub axis: [f64; 2],
    pub inner: f64,
    pub outer: f64,
    pub restore: f64,
    /// 肩/上肢/下肢的固定端（起点位移为 0）；其余部位为 `None`。
    pub fixed_end: Option<[f64; 2]>,
    pub range_object_id: Option<String>,
    pub protect_object_id: Option<String>,
    pub exclude_object_id: Option<String>,
    pub calibrated: bool,
}

/// 标定/调整结果：未通过时 `ok=false` 且不写文档，`previous`/`part` 保留当前值。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ShapingActionWire {
    pub ok: bool,
    pub reason: String,
    pub hint: String,
    /// 折叠风险时给出的可接受位移上限（与请求同号）。
    pub limit: Option<f64>,
    pub revision: u64,
    pub changed: bool,
    pub entry_id: String,
    pub part: Option<ShapingPartWire>,
    pub previous: Option<ShapingPartWire>,
}

/// V4-17/14：部位参数预检结果：通过时附上候选整段供统一手势预览/确认，
/// 不通过时 `action` 给出原因与可接受上限，`segment` 为空且不写文档。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ShapingPreviewWire {
    pub action: ShapingActionWire,
    pub segment: Option<RefineSegment>,
}

fn geometry_wire(geometry: &PartGeometry) -> ShapingGeometryWire {
    ShapingGeometryWire {
        start: [geometry.start.x, geometry.start.y],
        end: [geometry.end.x, geometry.end.y],
        center: [geometry.center.x, geometry.center.y],
        boundary: geometry.boundary,
    }
}

fn part_wire(entry_id: &str, part: &BodyPart) -> ShapingPartWire {
    let kind = crate::refine_candidates::kind_str(part.kind).to_string();
    let side = crate::refine_candidates::side_str(part.side).to_string();
    let fixed = matches!(
        part.kind,
        BodyPartKind::Shoulder | BodyPartKind::UpperLimb | BodyPartKind::LowerLimb
    )
    .then(|| {
        part.geometry
            .as_ref()
            .map(|geometry| [geometry.start.x, geometry.start.y])
    })
    .flatten();
    ShapingPartWire {
        entry_id: entry_id.to_string(),
        part_id: part.part_id.clone(),
        kind,
        side,
        enabled: part.enabled,
        geometry: part.geometry.as_ref().map(geometry_wire),
        amount: part.params.amount,
        axis: part.params.axis,
        inner: part.params.inner,
        outer: part.params.outer,
        restore: part.restore,
        fixed_end: fixed,
        range_object_id: part.range_object_id.clone(),
        protect_object_id: part.protect_object_id.clone(),
        exclude_object_id: part.exclude_object_id.clone(),
        calibrated: part.geometry.is_some(),
    }
}

/// 过渡空间：外半径与内半径之间至少保留部位尺寸的 10%（不小于 0.5 源像素）。
fn transition_ok(boundary: f64, inner: f64, outer: f64) -> bool {
    if outer <= inner || !boundary.is_finite() {
        return false;
    }
    let min_gap = (boundary * 0.1).max(0.5);
    (outer - inner) >= min_gap
}

fn failure(
    reason: &str,
    hint: String,
    limit: Option<f64>,
    revision: u64,
    entry_id: &str,
    current: Option<ShapingPartWire>,
) -> ShapingActionWire {
    ShapingActionWire {
        ok: false,
        reason: reason.to_string(),
        hint,
        limit,
        revision,
        changed: false,
        entry_id: entry_id.to_string(),
        previous: current.clone(),
        part: current,
    }
}

/// 在候选段上核对局部折叠风险（不含自由液化的纯几何位移）。
#[allow(
    clippy::similar_names,
    reason = "有限差分沿 x/y 的位移分量与导数分量成对命名，便于核对雅可比"
)]
fn shaping_field_ok(segment: &RefineSegment) -> bool {
    let Ok(field) = segment.compile() else {
        return false;
    };
    for entry in segment.shaping.entries.iter().filter(|entry| entry.enabled) {
        for part in entry.parts.iter().filter(|part| part.is_effective()) {
            let Some(geometry) = &part.geometry else {
                continue;
            };
            let outer = part.params.outer;
            let h = (outer / 32.0).max(0.1);
            let steps = 16_i32;
            let span = outer * 2.0;
            for gy in 0..=steps {
                for gx in 0..=steps {
                    let x = geometry.center.x - outer + span * f64::from(gx) / f64::from(steps);
                    let y = geometry.center.y - outer + span * f64::from(gy) / f64::from(steps);
                    let point = Point::new(x, y);
                    let [dx, dy] = field.displacement(point);
                    let [dx_x, dy_x] = field.displacement(Point::new(x + h, y));
                    let [dx_y, dy_y] = field.displacement(Point::new(x, y + h));
                    if ![dx, dy, dx_x, dy_x, dx_y, dy_y]
                        .iter()
                        .all(|value| value.is_finite())
                    {
                        return false;
                    }
                    let dxx = (dx_x - dx) / h;
                    let dyx = (dy_x - dy) / h;
                    let dxy = (dx_y - dx) / h;
                    let dyy = (dy_y - dy) / h;
                    let det = (1.0 + dxx) * (1.0 + dyy) - dxy * dyx;
                    let grad = dxx.abs().max(dxy.abs()).max(dyx.abs()).max(dyy.abs());
                    if det <= 0.2 || grad >= 0.95 {
                        return false;
                    }
                }
            }
        }
    }
    true
}

/// 折叠核对：可逆则通过；否则二分求同号的安全位移上限。
fn fold_check(candidate: &RefineSegment, entry_id: &str, part_id: &str) -> (bool, Option<f64>) {
    let mut check = candidate.clone();
    // 去掉自由液化，只核对人物形变；核对段不依赖冻结覆盖，用占位范围使部位生效。
    check.liquify = lumicraft_core::LiquifyGroup::default();
    for entry in &mut check.shaping.entries {
        for part in &mut entry.parts {
            if part.range_object_id.is_none() && part.geometry.is_some() {
                part.range_object_id = Some("fold-check".to_string());
            }
        }
    }
    if shaping_field_ok(&check) {
        return (true, None);
    }
    let original = check
        .shaping
        .entries
        .iter()
        .find(|entry| entry.entry_id == entry_id)
        .and_then(|entry| entry.parts.iter().find(|part| part.part_id == part_id))
        .map_or(0.0, |part| part.params.amount);
    let sign = if original < 0.0 { -1.0 } else { 1.0 };
    let mut lo = 0.0_f64;
    let mut hi = original.abs();
    for _ in 0..12 {
        let mid = f64::midpoint(lo, hi);
        let target = check
            .shaping
            .entries
            .iter_mut()
            .find(|entry| entry.entry_id == entry_id)
            .and_then(|entry| entry.parts.iter_mut().find(|part| part.part_id == part_id));
        let Some(target) = target else { break };
        target.params.amount = sign * mid;
        if shaping_field_ok(&check) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    (false, Some((lo * sign * 100.0).floor() / 100.0))
}

fn find_part<'a>(
    segment: &'a RefineSegment,
    entry_id: &str,
    part_id: &str,
) -> Option<&'a BodyPart> {
    segment
        .shaping
        .entries
        .iter()
        .find(|entry| entry.entry_id == entry_id)
        .and_then(|entry| entry.parts.iter().find(|part| part.part_id == part_id))
}

fn find_part_mut<'a>(
    segment: &'a mut RefineSegment,
    entry_id: &str,
    part_id: &str,
) -> Option<&'a mut BodyPart> {
    segment
        .shaping
        .entries
        .iter_mut()
        .find(|entry| entry.entry_id == entry_id)
        .and_then(|entry| entry.parts.iter_mut().find(|part| part.part_id == part_id))
}

struct PreparedShapingAdjust {
    segment: RefineSegment,
    previous: Option<ShapingPartWire>,
    part: ShapingPartWire,
    revision: u64,
}

impl EditorService {
    /// 校验并生成/绑定部位支撑覆盖：本人边界 ×（1−邻人交叠），平滑过渡到人物边缘。
    fn build_support_cover(
        &self,
        archive: &Archive,
        doc: &EditDocument,
        person_object_id: &str,
        source_hex: &str,
        source_size: (u32, u32),
    ) -> Result<((u32, u32), Vec<f32>), ServiceError> {
        let boundary = load_person_boundary(archive, person_object_id, source_hex, source_size)?;
        let neighbors = load_neighbors(archive, doc, person_object_id, source_hex, source_size);
        let (sw, sh) = source_size;
        let (width, height) = cover_dimensions(sw, sh);
        let _lease = self.budget.try_acquire(
            crate::budget::BudgetKind::External,
            u64::from(width) * u64::from(height) * 4,
        )?;
        let samples = cover_samples(sw, sh, width, height, |x, y| {
            let base = boundary.weight_at(x, y).clamp(0.0, 1.0);
            let neighbor = neighbors
                .iter()
                .map(|cover| cover.weight_at(x, y).clamp(0.0, 1.0))
                .fold(0.0_f32, f32::max);
            (base * (1.0 - neighbor)).clamp(0.0, 1.0)
        });
        if samples.iter().all(|value| *value <= 1.0e-6) {
            return Err(ServiceError::Fault("shaping.support_empty"));
        }
        Ok(((width, height), samples))
    }

    /// V4-17/10：手工标定（或重标定）脸形/身形部位。
    ///
    /// 保留已有位移量、恢复与保护/排除引用；缺条目时按同一人物补建，缺支撑时
    /// 生成本人边界支撑。过渡不足或可能折叠时返回 `ok=false` 且不写文档。
    ///
    /// # Errors
    /// 无会话、部位标签非法、人物归属不符、条目容量已满或档库写失败。
    #[allow(
        clippy::too_many_lines,
        reason = "标定需在同一处核对锚点、过渡、折叠、旧保护与支撑覆盖"
    )]
    pub fn calibrate_shaping_part(
        &self,
        req: &ShapingCalibrateRequest,
    ) -> Result<ShapingActionWire, ServiceError> {
        let (session, doc, revision) = self.current_doc_and_source()?;
        let source_hex = session.source.identity.as_hex();
        let source_size = session.source.effective_size;
        let template = crate::refine_candidates::template_for(&req.part_id)
            .ok_or(ServiceError::Fault("shaping.part_invalid"))?;
        let mut segment = doc.refine.clone().unwrap_or_default();

        // 定位或补建条目：优先按给定形变条目，其次按本人对象配对，最后从精修条目取本人对象。
        let entry_index = if !req.entry_id.is_empty()
            && let Some(index) = segment
                .shaping
                .entries
                .iter()
                .position(|entry| entry.entry_id == req.entry_id)
        {
            if !req.person_object_id.is_empty()
                && segment.shaping.entries[index].person_object_id != req.person_object_id
            {
                return Err(ServiceError::Fault("shaping.person_binding"));
            }
            index
        } else if let Some(index) = (!req.person_object_id.is_empty())
            .then(|| {
                segment
                    .shaping
                    .entries
                    .iter()
                    .position(|entry| entry.person_object_id == req.person_object_id)
            })
            .flatten()
        {
            index
        } else {
            let person_object_id = if !req.person_object_id.is_empty() {
                req.person_object_id.clone()
            } else if let Some(portrait) = doc
                .portrait
                .as_ref()
                .and_then(|portrait| portrait.find(&req.entry_id))
            {
                portrait.person_object_id.clone()
            } else {
                return Err(ServiceError::Fault("shaping.person_missing"));
            };
            if segment.shaping.entries.len() >= REFINE_MAX_ENTRIES {
                return Err(ServiceError::Fault("shaping.entries_full"));
            }
            segment.shaping.entries.push(ShapingEntry {
                entry_id: crate::archive::new_id("shape-"),
                person_object_id,
                enabled: true,
                parts: Vec::new(),
            });
            segment.shaping.entries.len() - 1
        };
        let entry_id = segment.shaping.entries[entry_index].entry_id.clone();
        let person_object_id = segment.shaping.entries[entry_index]
            .person_object_id
            .clone();
        let existing = segment.shaping.entries[entry_index]
            .parts
            .iter()
            .find(|part| part.part_id == req.part_id)
            .cloned();
        let previous_wire = existing.as_ref().map(|part| part_wire(&entry_id, part));

        // 锚点与过渡校验：只接受落在照片内、可分辨且有过渡空间的两点。
        let start = Point::new(req.start[0], req.start[1]);
        let end = Point::new(req.end[0], req.end[1]);
        let inside = |point: &Point| {
            point.x.is_finite()
                && point.y.is_finite()
                && point.x >= 0.0
                && point.y >= 0.0
                && point.x <= f64::from(source_size.0)
                && point.y <= f64::from(source_size.1)
        };
        let length = (end.x - start.x).hypot(end.y - start.y);
        if !inside(&start) || !inside(&end) || length < 2.0 {
            let hint = if !inside(&start) || !inside(&end) {
                "锚点超出照片范围，请重新点选".to_string()
            } else {
                "两个锚点过近，请分别点选固定端与移动端".to_string()
            };
            return Ok(failure(
                "anchor_invalid",
                hint,
                None,
                revision,
                &entry_id,
                previous_wire,
            ));
        }
        let boundary = req
            .boundary
            .filter(|value| value.is_finite() && *value > 0.0)
            .unwrap_or_else(|| (length * 0.5).max(1.0));
        let direction = [(end.x - start.x) / length, (end.y - start.y) / length];
        let axis = match template.kind {
            BodyPartKind::Brow | BodyPartKind::Shoulder => [direction[1], -direction[0]],
            _ => direction,
        };
        let inner = req
            .inner
            .filter(|value| value.is_finite())
            .unwrap_or_else(|| (length * 0.25).max(1.0));
        let outer = req
            .outer
            .filter(|value| value.is_finite())
            .unwrap_or_else(|| (length * 0.8).max(inner + 1.0));
        let geometry = PartGeometry {
            start,
            end,
            center: Point::new(f64::midpoint(start.x, end.x), f64::midpoint(start.y, end.y)),
            boundary,
        };
        let preserved_amount = existing.as_ref().map_or(0.0, |part| part.params.amount);
        let preserved_restore = existing.as_ref().map_or(0.0, |part| part.restore);
        let params = PartParams {
            amount: preserved_amount,
            axis,
            inner,
            outer,
        };
        if params.validate().is_err() || !transition_ok(boundary, inner, outer) {
            let min_gap = (boundary * 0.1).max(0.5);
            let hint = format!(
                "过渡空间不足：外半径与内半径至少相差 {min_gap:.1} 源像素，请加大范围或降低边界"
            );
            return Ok(failure(
                "transition_insufficient",
                hint,
                None,
                revision,
                &entry_id,
                previous_wire,
            ));
        }

        let candidate_part = BodyPart {
            part_id: req.part_id.clone(),
            kind: template.kind,
            side: template.side,
            enabled: existing.as_ref().is_none_or(|part| part.enabled),
            geometry: Some(geometry),
            params,
            range_object_id: existing
                .as_ref()
                .and_then(|part| part.range_object_id.clone()),
            protect_object_id: existing
                .as_ref()
                .and_then(|part| part.protect_object_id.clone()),
            exclude_object_id: existing
                .as_ref()
                .and_then(|part| part.exclude_object_id.clone()),
            restore: preserved_restore,
        };
        let entry_parts = &mut segment.shaping.entries[entry_index].parts;
        if let Some(index) = entry_parts
            .iter()
            .position(|part| part.part_id == req.part_id)
        {
            entry_parts[index] = candidate_part;
        } else {
            if entry_parts.len() >= REFINE_MAX_PARTS {
                return Err(ServiceError::Fault("shaping.parts_full"));
            }
            entry_parts.push(candidate_part);
        }

        let (fold_ok, limit) = fold_check(&segment, &entry_id, &req.part_id);
        if !fold_ok {
            let safe = limit.unwrap_or(0.0);
            let hint = format!(
                "位移可能折叠或拉伸过度；当前过渡下位移量约不超过 {safe:.2}，可降低力度、调整边界或加保护"
            );
            return Ok(failure(
                "fold_risk",
                hint,
                limit,
                revision,
                &entry_id,
                previous_wire,
            ));
        }

        // 缺支撑时按本人边界（扣邻人）生成；已有支撑与保护/排除引用保留。
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let needs_support = find_part(&segment, &entry_id, &req.part_id)
            .is_some_and(|part| part.range_object_id.is_none());
        if needs_support {
            let ((width, height), samples) = self.build_support_cover(
                &archive,
                &doc,
                &person_object_id,
                &source_hex,
                source_size,
            )?;
            let snapshot = lumicraft_io::snapshot_with_document(&session.source, &doc, revision);
            let wire = self.store_frozen_cover(
                "shaping-support-",
                &snapshot,
                source_size,
                (width, height),
                samples,
            )?;
            if let Some(part) = find_part_mut(&mut segment, &entry_id, &req.part_id) {
                part.range_object_id = Some(wire.object_id);
            }
        }

        let outcome = self.apply_refine_segment(Some(segment))?;
        let committed = self.document().unwrap_or(doc);
        let current = committed
            .refine
            .as_ref()
            .and_then(|segment| find_part(segment, &entry_id, &req.part_id))
            .map(|part| part_wire(&entry_id, part));
        Ok(ShapingActionWire {
            ok: true,
            reason: String::new(),
            hint: if previous_wire.is_some() {
                "已重标定；原位移量、恢复与保护保留，可撤销".to_string()
            } else {
                "已标定并生成支撑范围；可调位移量与保护".to_string()
            },
            limit: None,
            revision: outcome.revision(),
            changed: outcome.changed(),
            entry_id,
            part: current,
            previous: previous_wire,
        })
    }

    /// V4-17/10：调整部位位移量、边界、过渡半径、方向或恢复权重。
    ///
    /// 先核对过渡空间与折叠风险；不通过时返回 `ok=false` 与可接受上限，不写文档。
    ///
    /// # Errors
    /// 无会话、条目/部位不存在、参数非法或档库写失败。
    pub fn adjust_shaping_part(
        &self,
        entry_id: &str,
        part_id: &str,
        adjust: &ShapingPartAdjust,
    ) -> Result<ShapingActionWire, ServiceError> {
        let (_session, doc, _revision) = self.current_doc_and_source()?;
        let prepared = match self.prepare_shaping_adjust(entry_id, part_id, adjust)? {
            Ok(prepared) => prepared,
            Err(rejected) => return Ok(rejected),
        };
        let outcome = self.apply_refine_segment(Some(prepared.segment))?;
        let committed = self.document().unwrap_or(doc);
        let updated = committed
            .refine
            .as_ref()
            .and_then(|segment| find_part(segment, entry_id, part_id))
            .map(|part| part_wire(entry_id, part));
        Ok(ShapingActionWire {
            ok: true,
            reason: String::new(),
            hint: "已更新部位参数".to_string(),
            limit: None,
            revision: outcome.revision(),
            changed: outcome.changed(),
            entry_id: entry_id.to_string(),
            part: updated,
            previous: prepared.previous,
        })
    }

    /// V4-17/14：只核对并生成候选整段，不写文档；供部位参数走统一手势预览/确认。
    ///
    /// # Errors
    /// 无会话或条目/部位不存在。
    pub fn preview_shaping_adjust(
        &self,
        entry_id: &str,
        part_id: &str,
        adjust: &ShapingPartAdjust,
    ) -> Result<ShapingPreviewWire, ServiceError> {
        match self.prepare_shaping_adjust(entry_id, part_id, adjust)? {
            Ok(prepared) => Ok(ShapingPreviewWire {
                action: ShapingActionWire {
                    ok: true,
                    reason: String::new(),
                    hint: "已核对部位参数".to_string(),
                    limit: None,
                    revision: prepared.revision,
                    changed: false,
                    entry_id: entry_id.to_string(),
                    part: Some(prepared.part),
                    previous: prepared.previous,
                },
                segment: Some(prepared.segment),
            }),
            Err(action) => Ok(ShapingPreviewWire {
                action,
                segment: None,
            }),
        }
    }

    /// 在候选段上应用调整并核对参数、过渡空间与折叠；不写文档。
    #[allow(
        clippy::too_many_lines,
        reason = "调整需在同一处核对范围、过渡、折叠与当前部位读数"
    )]
    fn prepare_shaping_adjust(
        &self,
        entry_id: &str,
        part_id: &str,
        adjust: &ShapingPartAdjust,
    ) -> Result<Result<PreparedShapingAdjust, ShapingActionWire>, ServiceError> {
        let (_session, doc, revision) = self.current_doc_and_source()?;
        let mut segment = doc.refine.clone().unwrap_or_default();
        let Some(current_part) = find_part(&segment, entry_id, part_id).cloned() else {
            return Err(ServiceError::Fault("shaping.part_missing"));
        };
        let current_wire = Some(part_wire(entry_id, &current_part));
        let invalid = |hint: String| {
            failure(
                "params_invalid",
                hint,
                None,
                revision,
                entry_id,
                current_wire.clone(),
            )
        };
        if let Some(amount) = adjust.amount
            && (!amount.is_finite() || !(-1.0..=1.0).contains(&amount))
        {
            return Ok(Err(invalid("位移量需在 -1 到 1 之间".to_string())));
        }
        if let Some(restore) = adjust.restore
            && (!restore.is_finite() || !(0.0..=1.0).contains(&restore))
        {
            return Ok(Err(invalid("恢复权重需在 0 到 1 之间".to_string())));
        }
        if let Some(boundary) = adjust.boundary
            && (!boundary.is_finite() || boundary <= 0.0)
        {
            return Ok(Err(invalid("边界半宽需大于 0".to_string())));
        }
        let Some(target) = find_part_mut(&mut segment, entry_id, part_id) else {
            return Err(ServiceError::Fault("shaping.part_missing"));
        };
        if let Some(amount) = adjust.amount {
            target.params.amount = amount;
        }
        if let Some(restore) = adjust.restore {
            target.restore = restore;
        }
        if let Some(axis) = adjust.axis {
            target.params.axis = axis;
        }
        if let Some(inner) = adjust.inner {
            target.params.inner = inner;
        }
        if let Some(outer) = adjust.outer {
            target.params.outer = outer;
        }
        if let Some(boundary) = adjust.boundary {
            if let Some(geometry) = target.geometry.as_mut() {
                geometry.boundary = boundary;
            } else {
                return Ok(Err(invalid("该部位尚未标定，无法调整边界".to_string())));
            }
        }
        if target.params.validate().is_err() {
            return Ok(Err(invalid(
                "部位参数无效：内外半径需为正且外半径大于内半径，方向需为单位向量".to_string(),
            )));
        }
        if let Some(geometry) = target.geometry.as_ref()
            && !transition_ok(geometry.boundary, target.params.inner, target.params.outer)
        {
            let min_gap = (geometry.boundary * 0.1).max(0.5);
            let hint = format!(
                "过渡空间不足：外半径与内半径至少相差 {min_gap:.1} 源像素，请加大过渡或降低边界"
            );
            return Ok(Err(failure(
                "transition_insufficient",
                hint,
                None,
                revision,
                entry_id,
                current_wire,
            )));
        }
        let (fold_ok, limit) = fold_check(&segment, entry_id, part_id);
        if !fold_ok {
            let safe = limit.unwrap_or(0.0);
            let hint = format!(
                "该力度可能折叠或拉伸过度；当前边界与过渡下位移量约不超过 {safe:.2}，已保留原值"
            );
            return Ok(Err(failure(
                "fold_risk",
                hint,
                limit,
                revision,
                entry_id,
                current_wire,
            )));
        }
        let part = find_part(&segment, entry_id, part_id)
            .map(|part| part_wire(entry_id, part))
            .ok_or(ServiceError::Fault("shaping.part_missing"))?;
        Ok(Ok(PreparedShapingAdjust {
            segment,
            previous: current_wire,
            part,
            revision,
        }))
    }

    /// V4-17/10：在既有支撑/保护/排除覆盖上补画或擦除笔迹。
    ///
    /// 支撑裁剪到「本人边界 ×（1−邻人交叠）」；保护/排除裁剪到本人边界并支持
    /// 擦除叠加。支撑结果全空时拒绝。
    ///
    /// # Errors
    /// 模式/笔迹非法、条目或部位不存在、本人边界缺失、旧对象缺失或来源不符。
    #[allow(
        clippy::too_many_lines,
        reason = "补画需在同一处核对旧覆盖、本人边界、邻人、模式与预算"
    )]
    pub fn paint_shaping_range(
        &self,
        entry_id: &str,
        part_id: &str,
        mode: &str,
        strokes: &[BrushStroke],
    ) -> Result<crate::manual_mask_range::RangeConfirmWire, ServiceError> {
        if !matches!(mode, "support" | "protect" | "exclude") {
            return Err(ServiceError::Fault("shaping.mode_invalid"));
        }
        if strokes.is_empty() {
            return Err(ServiceError::Fault("shaping.stroke_empty"));
        }
        for stroke in strokes {
            stroke
                .validate()
                .map_err(|_| ServiceError::Fault("shaping.stroke"))?;
        }
        let (session, doc, revision) = self.current_doc_and_source()?;
        let source_hex = session.source.identity.as_hex();
        let source_size = session.source.effective_size;
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let segment = doc.refine.clone().unwrap_or_default();
        let entry = segment
            .shaping
            .entries
            .iter()
            .find(|entry| entry.entry_id == entry_id)
            .ok_or(ServiceError::Fault("shaping.entry_missing"))?;
        let part = entry
            .parts
            .iter()
            .find(|part| part.part_id == part_id)
            .ok_or(ServiceError::Fault("shaping.part_missing"))?;
        let old_id = match mode {
            "support" => part.range_object_id.clone(),
            "protect" => part.protect_object_id.clone(),
            _ => part.exclude_object_id.clone(),
        };
        let old = optional_cover(&archive, old_id.as_deref(), &source_hex, source_size)?;
        let boundary =
            load_person_boundary(&archive, &entry.person_object_id, &source_hex, source_size)?;
        let neighbors = load_neighbors(
            &archive,
            &doc,
            &entry.person_object_id,
            &source_hex,
            source_size,
        );
        let (sw, sh) = source_size;
        let (width, height) = cover_dimensions(sw, sh);
        let _lease = self.budget.try_acquire(
            crate::budget::BudgetKind::External,
            u64::from(width) * u64::from(height) * 4,
        )?;
        let samples = cover_samples(sw, sh, width, height, |x, y| {
            let previous = old
                .as_ref()
                .map_or(0.0, |cover| cover.weight_at(x, y).clamp(0.0, 1.0));
            let mut weight = lumicraft_core::local::compose_strokes_from(previous, strokes, x, y)
                .clamp(0.0, 1.0);
            let person = boundary.weight_at(x, y).clamp(0.0, 1.0);
            if mode == "support" {
                let neighbor = neighbors
                    .iter()
                    .map(|cover| cover.weight_at(x, y).clamp(0.0, 1.0))
                    .fold(0.0_f32, f32::max);
                weight *= person * (1.0 - neighbor);
            } else {
                weight *= person;
            }
            weight.clamp(0.0, 1.0)
        });
        if mode == "support" && samples.iter().all(|value| *value <= 1.0e-6) {
            return Err(ServiceError::Fault("shaping.support_empty"));
        }
        let prefix = match mode {
            "support" => "shaping-support-",
            "protect" => "shaping-protect-",
            _ => "shaping-exclude-",
        };
        let snapshot = lumicraft_io::snapshot_with_document(&session.source, &doc, revision);
        self.store_frozen_cover(prefix, &snapshot, source_size, (width, height), samples)
    }

    /// V4-17/10：把新生成的支撑/保护/排除对象绑定到部位（一步提交，可撤销）。
    ///
    /// # Errors
    /// 无会话、模式非法、对象缺失或来源不符、条目/部位不存在或档库写失败。
    pub fn bind_shaping_range(
        &self,
        entry_id: &str,
        part_id: &str,
        object_id: &str,
        mode: &str,
    ) -> Result<ShapingActionWire, ServiceError> {
        if !matches!(mode, "support" | "protect" | "exclude") {
            return Err(ServiceError::Fault("shaping.mode_invalid"));
        }
        let (session, doc, _revision) = self.current_doc_and_source()?;
        let source_hex = session.source.identity.as_hex();
        let source_size = session.source.effective_size;
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        load_range_cover(&archive, object_id, &source_hex, source_size)?
            .ok_or(ServiceError::Fault("shaping.range_missing"))?;
        let mut segment = doc.refine.clone().unwrap_or_default();
        let previous = find_part(&segment, entry_id, part_id).map(|part| part_wire(entry_id, part));
        let target = find_part_mut(&mut segment, entry_id, part_id)
            .ok_or(ServiceError::Fault("shaping.part_missing"))?;
        match mode {
            "support" => target.range_object_id = Some(object_id.to_string()),
            "protect" => target.protect_object_id = Some(object_id.to_string()),
            _ => target.exclude_object_id = Some(object_id.to_string()),
        }
        let outcome = self.apply_refine_segment(Some(segment))?;
        let committed = self.document().unwrap_or(doc);
        let current = committed
            .refine
            .as_ref()
            .and_then(|segment| find_part(segment, entry_id, part_id))
            .map(|part| part_wire(entry_id, part));
        Ok(ShapingActionWire {
            ok: true,
            reason: String::new(),
            hint: match mode {
                "support" => "支撑范围已更新；可撤销".to_string(),
                "protect" => "保护范围已更新；可撤销".to_string(),
                _ => "排除范围已更新；可撤销".to_string(),
            },
            limit: None,
            revision: outcome.revision(),
            changed: outcome.changed(),
            entry_id: entry_id.to_string(),
            part: current,
            previous,
        })
    }

    /// 装载部位当前有效覆盖并读取部位；禁用的组/条目/部位不产生位移。
    #[allow(
        clippy::type_complexity,
        reason = "返回有效覆盖、当前部位与源尺寸，供权重与检查图共用"
    )]
    fn shaping_covers_and_part(
        &self,
        entry_id: &str,
        part_id: &str,
    ) -> Result<(EffectiveCovers, Option<BodyPart>, (u32, u32)), ServiceError> {
        let (session, doc, _) = self.current_doc_and_source()?;
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let source_hex = session.source.identity.as_hex();
        let source_size = session.source.effective_size;
        let part = doc
            .refine
            .as_ref()
            .and_then(|segment| {
                segment
                    .shaping
                    .entries
                    .iter()
                    .find(|entry| entry.entry_id == entry_id)
            })
            .and_then(|entry| {
                entry
                    .parts
                    .iter()
                    .find(|part| part.part_id == part_id)
                    .map(|part| (entry.enabled, part.clone()))
            });
        let active = doc
            .refine
            .as_ref()
            .is_some_and(|segment| segment.shaping.enabled)
            && part.as_ref().is_some_and(|(entry_enabled, part)| {
                *entry_enabled && part.enabled && part.geometry.is_some()
            });
        let covers = Self::load_effective_covers(
            &doc,
            entry_id,
            &format!("shaping:{part_id}"),
            &archive,
            &source_hex,
            source_size,
        )?;
        let part = part.and_then(|(_, part)| active.then_some(part));
        Ok((covers, part, source_size))
    }

    fn shaping_kind_weight(
        covers: &EffectiveCovers,
        part: Option<&BodyPart>,
        kind: &str,
        x: f32,
        y: f32,
    ) -> f32 {
        match kind {
            "support" => covers.support_weight_at(x, y),
            "protect" => covers.protect_weight_at(x, y),
            "exclude" => covers.exclude_weight_at(x, y),
            _ => {
                let Some(part) = part else {
                    return 0.0;
                };
                let Some(geometry) = &part.geometry else {
                    return 0.0;
                };
                let geometry_weight =
                    part_geometry_weight(part, geometry, Point::new(f64::from(x), f64::from(y)));
                covers.shaping_action_weight(x, y, geometry_weight, part.restore)
            }
        }
    }

    /// V4-17/10：查询部位在源点的实际位移权重（作用区/支撑/保护/排除）。
    ///
    /// # Errors
    /// 无会话、条目/部位不存在、本人边界或引用对象缺失/来源不符。
    pub fn shaping_effective_weight(
        &self,
        entry_id: &str,
        part_id: &str,
        kind: &str,
        x: f32,
        y: f32,
    ) -> Result<f32, ServiceError> {
        let (covers, part, _) = self.shaping_covers_and_part(entry_id, part_id)?;
        Ok(Self::shaping_kind_weight(
            &covers,
            part.as_ref(),
            kind,
            x,
            y,
        ))
    }

    /// V4-17/10：生成部位作用区/支撑/保护/排除的源网格检查图。
    ///
    /// # Errors
    /// 无会话、条目/部位不存在、本人边界或引用对象缺失/来源不符。
    pub fn shaping_effective_overlay(
        &self,
        entry_id: &str,
        part_id: &str,
        kind: &str,
        mode: &str,
    ) -> Result<MaskOverlay, ServiceError> {
        let (covers, part, source_size) = self.shaping_covers_and_part(entry_id, part_id)?;
        Ok(coverage_overlay(source_size, mode, |x, y| {
            Self::shaping_kind_weight(&covers, part.as_ref(), kind, x, y)
        }))
    }

    /// V4-17/10：按呈现帧可见网格渲染部位作用区/支撑/保护/排除视图。
    ///
    /// 激活或修订变化、网格越界一律拒绝，避免旧映射贴到新帧。
    ///
    /// # Errors
    /// 无会话、激活/修订不符、几何或形变不可用、目标缺失或预算不足。
    #[allow(
        clippy::too_many_lines,
        reason = "作用区视图需在同一处核对帧身份、几何、形变与部位有效覆盖"
    )]
    pub fn shaping_overlay_view(
        &self,
        entry_id: &str,
        part_id: &str,
        kind: &str,
        spec: &MaskOverlayViewSpec,
    ) -> Result<MaskOverlayView, ServiceError> {
        let (source_size, snapshot, doc) = {
            let state = crate::batch_export::lock(&self.state)?;
            let session = state.session.as_ref().ok_or(ServiceError::NoSession)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if state.activation_id != spec.activation || ledger.revision() != spec.revision {
                return Err(ServiceError::Stale("shaping.view_revision"));
            }
            let doc = ledger.draft().unwrap_or_else(|| ledger.confirmed()).clone();
            let snapshot =
                lumicraft_io::snapshot_with_document(&session.source, &doc, ledger.revision());
            (session.source.effective_size, snapshot, doc)
        };
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let source_hex = snapshot.source.as_hex().to_owned();
        let (entry_enabled, part) = doc
            .refine
            .as_ref()
            .and_then(|segment| {
                segment
                    .shaping
                    .entries
                    .iter()
                    .find(|entry| entry.entry_id == entry_id)
                    .map(|entry| (entry.enabled, entry))
            })
            .map_or((false, None), |(enabled, entry)| {
                (
                    enabled,
                    entry.parts.iter().find(|part| part.part_id == part_id),
                )
            });
        let part = part.ok_or(ServiceError::Fault("shaping.part_missing"))?;
        let active = doc
            .refine
            .as_ref()
            .is_some_and(|segment| segment.shaping.enabled)
            && entry_enabled
            && part.enabled
            && part.geometry.is_some();
        let covers = Self::load_effective_covers(
            &doc,
            entry_id,
            &format!("shaping:{part_id}"),
            &archive,
            &source_hex,
            source_size,
        )?;
        let geometry = frame_geometry_of(&doc, source_size)?;
        let ranges =
            crate::manual_mask_range::resolve_range_bindings(self, &snapshot, source_size)?;
        let person = crate::person::resolve_person_attachment(self, &snapshot)?;
        let warp = crate::warp::resolve_warp_attachment(
            self,
            &snapshot,
            doc.warp.as_ref(),
            person.as_ref(),
        )?;
        let deform = lumicraft_core::DeformField::with_ranges(
            warp.as_ref().map(|attachment| &attachment.binding),
            doc.refine.as_ref(),
            &ranges,
        )
        .map_err(|_| ServiceError::Fault("mask.deform"))?;
        let max_side = spec.max_side.unwrap_or(512).clamp(16, 1024);
        let _lease = self.budget.try_acquire(
            crate::budget::BudgetKind::External,
            u64::from(max_side) * u64::from(max_side) * 4 + 128 * 1024,
        )?;
        let gray = spec.mode.as_deref() == Some("gray");
        let active_part = active.then_some(part);
        let (rgba, width, height) = render_view_overlay(
            &geometry,
            deform.is_effective().then_some(&deform),
            source_size,
            spec,
            gray,
            |x, y| Self::shaping_kind_weight(&covers, active_part, kind, x, y),
        )?;
        {
            let state = crate::batch_export::lock(&self.state)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if state.activation_id != spec.activation || ledger.revision() != spec.revision {
                return Err(ServiceError::Stale("shaping.view_revision"));
            }
        }
        Ok(MaskOverlayView {
            view_key: spec.view_key.clone(),
            request_id: String::new(),
            rgba,
            width,
            height,
            origin_x: spec.origin_x,
            origin_y: spec.origin_y,
            region_width: spec.grid_width,
            region_height: spec.grid_height,
            crop_view: spec.crop_view,
        })
    }
}
