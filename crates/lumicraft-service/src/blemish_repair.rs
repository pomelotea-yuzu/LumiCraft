//! V4-17/7 · 逐人祛瑕：全尺寸足迹校验、显式采用、按 ID 换源与删除、人物归属。
//!
//! 候选先在低分辨率代理上提示，但采用前必须在正式源网格 S 上核对目标与供体的
//! 全部有效像素（含供体双线性相邻像素），且都受本人有效皮肤、邻人排除与保护约束。
//! 逐人条目保存关联修复项 ID；修复本体、来源与顺序仍在取样修复段，换源保留 ID。

#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "源网格与笔刷半径有界，权重与像素坐标换算受控"
)]

use std::sync::Arc;

use lumicraft_core::{
    AutoCoverRef, CoverageMap, CoverageRect, EditDocument, GradientEnd, RANGE_GEOMETRY_VERSION,
    RANGE_OBJECT_SCHEMA_VERSION, RangeKind, RangeObjectRef, RepairEntry, RepairKind, RepairShape,
    SAMPLED_REPAIR_OPERATOR_VERSION, SampledRepair, SampledRepairSegment, SourceMode,
};
use serde::{Deserialize, Serialize};

use crate::portrait_coverage::EffectiveCovers;
use crate::{CommitOutcome, EditPatch, EditorService, ServiceError};

/// 一处逐人祛瑕的请求：源坐标中心、建议半径与可选来源锚点。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BlemishRepairRequest {
    pub x: f32,
    pub y: f32,
    pub radius: u32,
    #[serde(default)]
    pub source_anchor: Option<[f32; 2]>,
    #[serde(default)]
    pub strength: Option<f32>,
}

/// 全尺寸足迹核对结果（采用前与手动取样共用）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BlemishRepairPreviewWire {
    pub entry_id: String,
    pub person_object_id: String,
    pub repair_id: u32,
    pub existing: bool,
    pub target_anchor: [f32; 2],
    pub source_anchor: [f32; 2],
    pub radius: u32,
    pub valid: bool,
    /// 空串=有效；`target_outside`/`donor_outside`/`source_outside`。
    pub reason: String,
    pub target_pixels: u32,
    pub donor_pixels: u32,
    pub donor_cover_id: String,
}

/// 逐人祛瑕采用/换源/删除/启停回执。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BlemishRepairAdoptWire {
    pub entry_id: String,
    pub repair_id: u32,
    pub revision: u64,
    pub changed: bool,
    pub target_anchor: [f32; 2],
    pub source_anchor: [f32; 2],
    pub donor_cover_id: String,
}

fn normalize_point(x: f32, y: f32) -> GradientEnd {
    GradientEnd {
        x: x.floor() + 0.5,
        y: y.floor() + 0.5,
    }
}

fn circle_points(center: GradientEnd, radius: f32) -> Vec<(f32, f32)> {
    let r = radius.max(1.0);
    let x0 = (center.x - r).floor() as i32;
    let x1 = (center.x + r).ceil() as i32;
    let y0 = (center.y - r).floor() as i32;
    let y1 = (center.y + r).ceil() as i32;
    let mut points = Vec::new();
    for y in y0..=y1 {
        for x in x0..=x1 {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            if (px - center.x).hypot(py - center.y) < r {
                points.push((px, py));
            }
        }
    }
    if points.is_empty() {
        points.push((center.x, center.y));
    }
    points
}

fn target_points(shape: &RepairShape, anchor: GradientEnd) -> Vec<(f32, f32)> {
    match shape {
        RepairShape::Circle { center, radius, .. } => circle_points(*center, *radius),
        RepairShape::Brush { strokes } => {
            let mut points = Vec::new();
            for stroke in strokes {
                let r = stroke.radius.max(1.0);
                for path in &stroke.paths {
                    for point in path {
                        let center = normalize_point(point.x, point.y);
                        for item in circle_points(center, r) {
                            if !points.contains(&item) {
                                points.push(item);
                            }
                        }
                    }
                }
            }
            if points.is_empty() {
                points.push((anchor.x, anchor.y));
            }
            points
        }
        RepairShape::Area { .. } => vec![(anchor.x, anchor.y)],
    }
}

fn target_shape_points(center: GradientEnd, radius: f32) -> Vec<(f32, f32)> {
    circle_points(center, radius)
}

/// 核对目标与供体全部有效像素（含双线性相邻像素）是否落在有效覆盖内。
fn check_footprint(
    covers: &EffectiveCovers,
    source_size: (u32, u32),
    target_points: &[(f32, f32)],
    target_anchor: GradientEnd,
    source_anchor: GradientEnd,
) -> (bool, &'static str, u32, u32) {
    let (sw, sh) = (source_size.0 as f32, source_size.1 as f32);
    let mut target_pixels = 0_u32;
    for &(px, py) in target_points {
        if px < 0.0 || py < 0.0 || px >= sw || py >= sh {
            return (false, "target_outside", target_pixels, 0);
        }
        target_pixels += 1;
        if covers.weight_at(px, py) <= 0.0 {
            return (false, "target_outside", target_pixels, 0);
        }
    }
    let dx = source_anchor.x - target_anchor.x;
    let dy = source_anchor.y - target_anchor.y;
    let mut donor_pixels = 0_u32;
    for &(px, py) in target_points {
        let qx = px + dx;
        let qy = py + dy;
        let fx = qx - 0.5;
        let fy = qy - 0.5;
        if !fx.is_finite() || !fy.is_finite() || fx < 0.0 || fy < 0.0 {
            return (false, "donor_outside", target_pixels, donor_pixels);
        }
        let x0 = fx.floor() as u32;
        let y0 = fy.floor() as u32;
        let tx = fx - x0 as f32;
        let ty = fy - y0 as f32;
        for (ox, oy, weight) in [
            (0_u32, 0_u32, (1.0 - tx) * (1.0 - ty)),
            (1, 0, tx * (1.0 - ty)),
            (0, 1, (1.0 - tx) * ty),
            (1, 1, tx * ty),
        ] {
            if weight <= 0.0 {
                continue;
            }
            let x = x0 + ox;
            let y = y0 + oy;
            if x >= source_size.0 || y >= source_size.1 {
                return (false, "donor_outside", target_pixels, donor_pixels);
            }
            donor_pixels += 1;
            if covers.weight_at(x as f32 + 0.5, y as f32 + 0.5) <= 0.0 {
                return (false, "donor_outside", target_pixels, donor_pixels);
            }
        }
    }
    (true, "", target_pixels, donor_pixels)
}

fn find_valid_source(
    covers: &EffectiveCovers,
    source_size: (u32, u32),
    target_points: &[(f32, f32)],
    anchor: GradientEnd,
    radius: f32,
) -> Option<GradientEnd> {
    let dirs = [
        (1.0_f32, 0.0_f32),
        (-1.0, 0.0),
        (0.0, 1.0),
        (0.0, -1.0),
        (1.0, 1.0),
        (-1.0, 1.0),
        (1.0, -1.0),
        (-1.0, -1.0),
    ];
    let step = radius.max(2.0);
    for mult in [2.5_f32, 4.0, 6.0, 8.0, 11.0] {
        for (ux, uy) in dirs {
            let candidate =
                normalize_point(anchor.x + ux * step * mult, anchor.y + uy * step * mult);
            if candidate.x <= 0.0
                || candidate.y <= 0.0
                || candidate.x >= source_size.0 as f32
                || candidate.y >= source_size.1 as f32
            {
                continue;
            }
            let (valid, _, _, _) =
                check_footprint(covers, source_size, target_points, anchor, candidate);
            if valid {
                return Some(candidate);
            }
        }
    }
    None
}

fn find_candidate_repair_id(
    doc: &EditDocument,
    entry: &lumicraft_core::PortraitEntry,
    target: GradientEnd,
) -> Option<u32> {
    let segment = doc.sampled_repairs.as_ref()?;
    for item in &segment.items {
        let RepairEntry::Sampled(repair) = item else {
            continue;
        };
        let associated = entry.blemish_repair_ids.contains(&repair.id)
            || repair.donor_cover.as_ref().is_some_and(|cover| {
                entry.skin_object_id.as_deref() == Some(cover.object_id.as_str())
            });
        if !associated {
            continue;
        }
        if (repair.target_anchor.x - target.x).abs() < 0.75
            && (repair.target_anchor.y - target.y).abs() < 0.75
        {
            return Some(repair.id);
        }
    }
    None
}

fn next_repair_id(doc: &EditDocument) -> u32 {
    let mut max = 0_u32;
    if let Some(segment) = doc.sampled_repairs.as_ref() {
        for item in &segment.items {
            max = max.max(item.id());
        }
    }
    for spot in &doc.repair_spots {
        max = max.max(spot.id);
    }
    max.saturating_add(1)
}

/// 用冻结覆盖样点构造规范覆盖对象（供保护核对等临时求值）。
pub(crate) fn coverage_from_samples(
    source_hex: &str,
    source_size: (u32, u32),
    width: u32,
    height: u32,
    samples: Arc<[f32]>,
) -> Result<CoverageMap, ServiceError> {
    let reference = RangeObjectRef {
        object_id: "pending-cover".to_string(),
        kind: RangeKind::Luminance,
        schema: RANGE_OBJECT_SCHEMA_VERSION,
        source_hex: source_hex.to_string(),
        source_size,
        rect: CoverageRect {
            x0: 0,
            y0: 0,
            x1: source_size.0,
            y1: source_size.1,
        },
        width,
        height,
        content_id: String::new(),
        geometry_interpretation: RANGE_GEOMETRY_VERSION,
        object_version: 1,
    };
    lumicraft_core::build_range_coverage(&reference, width, height, samples)
        .map_err(|_| ServiceError::Fault("blemish.coverage"))
}

/// 核对条目已归属且启用的祛瑕项在新有效覆盖下是否仍有效；失效时阻断保护提交。
pub(crate) fn validate_blemish_repairs_with_covers(
    doc: &EditDocument,
    entry_id: &str,
    source_size: (u32, u32),
    covers: &EffectiveCovers,
) -> Result<(), ServiceError> {
    let Some(entry) = doc
        .portrait
        .as_ref()
        .and_then(|segment| segment.find(entry_id))
    else {
        return Ok(());
    };
    if entry.blemish_repair_ids.is_empty() {
        return Ok(());
    }
    let Some(segment) = doc.sampled_repairs.as_ref() else {
        return Ok(());
    };
    for item in &segment.items {
        let RepairEntry::Sampled(repair) = item else {
            continue;
        };
        if !entry.blemish_repair_ids.contains(&repair.id) || !repair.enabled {
            continue;
        }
        let points = target_points(&repair.target, repair.target_anchor);
        let (valid, _, _, _) = check_footprint(
            covers,
            source_size,
            &points,
            repair.target_anchor,
            repair.source_anchor,
        );
        if !valid {
            return Err(ServiceError::Fault("blemish.protection_invalid"));
        }
    }
    Ok(())
}

fn outcome_parts(outcome: &CommitOutcome) -> (u64, bool) {
    (outcome.revision(), outcome.changed())
}

impl EditorService {
    fn entry_skin(
        doc: &EditDocument,
        entry_id: &str,
    ) -> Result<(lumicraft_core::PortraitEntry, String, String), ServiceError> {
        let entry = doc
            .portrait
            .as_ref()
            .and_then(|segment| segment.find(entry_id))
            .cloned()
            .ok_or(ServiceError::Fault("portrait.entry_missing"))?;
        let skin = entry
            .skin_object_id
            .clone()
            .ok_or(ServiceError::Fault("portrait.range_missing"))?;
        if entry.person_object_id.is_empty() {
            return Err(ServiceError::Fault("portrait.person_missing"));
        }
        let person = entry.person_object_id.clone();
        Ok((entry, skin, person))
    }

    pub(crate) fn build_donor_cover(
        &self,
        doc: &EditDocument,
        source_hex: &str,
        source_size: (u32, u32),
        revision: u64,
        covers: &EffectiveCovers,
    ) -> Result<String, ServiceError> {
        let (sw, sh) = source_size;
        let (width, height) = crate::mask_overlay::cover_dimensions(sw, sh);
        let _lease = self.budget.try_acquire(
            crate::budget::BudgetKind::External,
            u64::from(width) * u64::from(height) * 4,
        )?;
        let samples = crate::mask_overlay::cover_samples(sw, sh, width, height, |x, y| {
            covers.weight_at(x, y)
        });
        let state = crate::lock(&self.state)?;
        let session = state.session.as_ref().ok_or(ServiceError::NoSession)?;
        let snapshot = lumicraft_io::snapshot_with_document(&session.source, doc, revision);
        drop(state);
        let _ = source_hex;
        self.store_frozen_cover(
            "blemish-donor-",
            &snapshot,
            source_size,
            (width, height),
            samples,
        )
        .map(|wire| wire.object_id)
    }

    /// V4-17/7：在正式源网格核对一处祛瑕的目标与供体足迹（不写编辑）。
    ///
    /// # Errors
    ///
    /// 条目/皮肤范围缺失、范围对象损坏、来源不符或无会话。
    #[allow(
        clippy::too_many_lines,
        reason = "核对需在同一处读取有效覆盖、目标足迹与来源搜索"
    )]
    pub fn preview_blemish_repair(
        &self,
        entry_id: &str,
        req: &BlemishRepairRequest,
    ) -> Result<BlemishRepairPreviewWire, ServiceError> {
        if !req.x.is_finite() || !req.y.is_finite() {
            return Err(ServiceError::Fault("blemish.target_outside"));
        }
        let (session, doc, _) = self.current_doc_and_source()?;
        let source_hex = session.source.identity.as_hex();
        let source_size = session.source.effective_size;
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let (entry, skin_id, person_id) = Self::entry_skin(&doc, entry_id)?;
        let covers = Self::load_effective_covers(
            &doc,
            entry_id,
            "skin",
            &archive,
            &source_hex,
            source_size,
        )?;
        let anchor = normalize_point(req.x, req.y);
        let radius = req.radius.clamp(1, 64);
        let points = target_shape_points(anchor, radius as f32);
        let repair_id = find_candidate_repair_id(&doc, &entry, anchor);
        let (existing, repair_id) = match repair_id {
            Some(id) => (true, id),
            None => (false, next_repair_id(&doc)),
        };
        let fallback_source = normalize_point(anchor.x + radius as f32 * 2.0, anchor.y);
        let (sw, sh) = (source_size.0 as f32, source_size.1 as f32);
        if anchor.x < 0.0 || anchor.y < 0.0 || anchor.x >= sw || anchor.y >= sh {
            return Ok(BlemishRepairPreviewWire {
                entry_id: entry_id.to_string(),
                person_object_id: person_id,
                repair_id,
                existing,
                target_anchor: [anchor.x, anchor.y],
                source_anchor: [fallback_source.x, fallback_source.y],
                radius,
                valid: false,
                reason: "target_outside".to_string(),
                target_pixels: 0,
                donor_pixels: 0,
                donor_cover_id: skin_id,
            });
        }
        let (target_valid, target_reason, target_pixels, _) =
            check_footprint(&covers, source_size, &points, anchor, anchor);
        if !target_valid {
            return Ok(BlemishRepairPreviewWire {
                entry_id: entry_id.to_string(),
                person_object_id: person_id,
                repair_id,
                existing,
                target_anchor: [anchor.x, anchor.y],
                source_anchor: [fallback_source.x, fallback_source.y],
                radius,
                valid: false,
                reason: target_reason.to_string(),
                target_pixels,
                donor_pixels: 0,
                donor_cover_id: skin_id,
            });
        }
        let (source, valid, reason, donor_pixels) = if let Some([sx, sy]) = req.source_anchor {
            if !sx.is_finite() || !sy.is_finite() {
                (fallback_source, false, "source_outside".to_string(), 0_u32)
            } else {
                let source = normalize_point(sx, sy);
                let (ok, why, _, donor) =
                    check_footprint(&covers, source_size, &points, anchor, source);
                (source, ok, why.to_string(), donor)
            }
        } else if let Some(source) =
            find_valid_source(&covers, source_size, &points, anchor, radius as f32)
        {
            let (ok, why, _, donor) =
                check_footprint(&covers, source_size, &points, anchor, source);
            (source, ok, why.to_string(), donor)
        } else {
            (fallback_source, false, "donor_outside".to_string(), 0_u32)
        };
        Ok(BlemishRepairPreviewWire {
            entry_id: entry_id.to_string(),
            person_object_id: person_id,
            repair_id,
            existing,
            target_anchor: [anchor.x, anchor.y],
            source_anchor: [source.x, source.y],
            radius,
            valid,
            reason,
            target_pixels,
            donor_pixels,
            donor_cover_id: skin_id,
        })
    }

    pub(crate) fn build_blemish_item(
        preview: &BlemishRepairPreviewWire,
        donor_cover_id: &str,
        person_id: &str,
        source_mode: SourceMode,
        strength: Option<f32>,
    ) -> SampledRepair {
        let target_anchor = GradientEnd {
            x: preview.target_anchor[0],
            y: preview.target_anchor[1],
        };
        let source_anchor = GradientEnd {
            x: preview.source_anchor[0],
            y: preview.source_anchor[1],
        };
        SampledRepair {
            id: preview.repair_id,
            kind: RepairKind::Point,
            enabled: true,
            strength: strength.unwrap_or(0.85).clamp(0.0, 1.0),
            algorithm_version: SAMPLED_REPAIR_OPERATOR_VERSION,
            target: RepairShape::Circle {
                center: target_anchor,
                radius: preview.radius as f32,
                feather: 0.5,
            },
            target_refine: lumicraft_core::CoverageRefine::default(),
            protection: None,
            boundary: Some(AutoCoverRef {
                object_id: person_id.to_string(),
                develop_prefix: String::new(),
            }),
            protection_cover: None,
            donor_cover: Some(AutoCoverRef {
                object_id: donor_cover_id.to_string(),
                develop_prefix: String::new(),
            }),
            target_anchor,
            source_anchor,
            source_mode,
            range_refs: Vec::new(),
        }
    }

    fn commit_blemish_patches(&self, patches: &[EditPatch]) -> Result<(u64, bool), ServiceError> {
        let token = self.begin_gesture()?;
        self.draft_apply(token, patches)?;
        let outcome = self.draft_commit(token)?;
        Ok(outcome_parts(&outcome))
    }

    /// V4-17/7：显式采用一处逐人祛瑕：写入取样修复项并关联当前人物条目（一步历史）。
    ///
    /// # Errors
    ///
    /// 足迹越界、条目/皮肤缺失、同一修复项归属他人、来源不符或提交失败。
    #[allow(
        clippy::too_many_lines,
        reason = "采用需在同一处完成全尺寸核对、冻结供体覆盖与双段一步提交"
    )]
    pub fn adopt_blemish_repair(
        &self,
        entry_id: &str,
        req: &BlemishRepairRequest,
    ) -> Result<BlemishRepairAdoptWire, ServiceError> {
        let preview = self.preview_blemish_repair(entry_id, req)?;
        if !preview.valid {
            return Err(ServiceError::Fault(match preview.reason.as_str() {
                "target_outside" => "blemish.target_outside",
                "donor_outside" => "blemish.donor_outside",
                _ => "blemish.source_outside",
            }));
        }
        let (session, doc, revision) = self.current_doc_and_source()?;
        let source_hex = session.source.identity.as_hex();
        let source_size = session.source.effective_size;
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let (_, _, person_id) = Self::entry_skin(&doc, entry_id)?;
        let covers = Self::load_effective_covers(
            &doc,
            entry_id,
            "skin",
            &archive,
            &source_hex,
            source_size,
        )?;
        let donor_cover_id =
            self.build_donor_cover(&doc, &source_hex, source_size, revision, &covers)?;
        let mode = if req.source_anchor.is_some() {
            SourceMode::Manual
        } else {
            SourceMode::Auto
        };
        let item =
            Self::build_blemish_item(&preview, &donor_cover_id, &person_id, mode, req.strength);
        let mut segment = doc
            .sampled_repairs
            .clone()
            .unwrap_or_else(SampledRepairSegment::default);
        if let Some(existing) = segment.items.iter_mut().find(|entry| entry.id() == item.id) {
            *existing = RepairEntry::Sampled(item);
        } else {
            segment.items.push(RepairEntry::Sampled(item));
        }
        let mut portrait = doc.portrait.clone().unwrap_or_default();
        for entry in &portrait.entries {
            if entry.entry_id != entry_id && entry.blemish_repair_ids.contains(&preview.repair_id) {
                return Err(ServiceError::Fault("blemish.owner_conflict"));
            }
        }
        let entry = portrait
            .find_mut(entry_id)
            .ok_or(ServiceError::Fault("portrait.entry_missing"))?;
        if !entry.blemish_repair_ids.contains(&preview.repair_id) {
            entry.blemish_repair_ids.push(preview.repair_id);
        }
        let (revision_now, changed) = self.commit_blemish_patches(&[
            EditPatch::SampledRepairs(Some(segment)),
            EditPatch::Portrait(Some(portrait)),
        ])?;
        Ok(BlemishRepairAdoptWire {
            entry_id: entry_id.to_string(),
            repair_id: preview.repair_id,
            revision: revision_now,
            changed,
            target_anchor: preview.target_anchor,
            source_anchor: preview.source_anchor,
            donor_cover_id,
        })
    }

    /// V4-17/7：按 ID 换源：只更新目标修复项的来源锚点与供体覆盖，保留 ID、归属与顺序。
    ///
    /// # Errors
    ///
    /// 修复项不存在或未归属该条目、足迹越界、目标/供体失效或提交失败。
    #[allow(
        clippy::too_many_lines,
        reason = "换源需按 ID 定位、重新核对全尺寸供体并原位更新"
    )]
    pub fn resample_blemish_repair(
        &self,
        entry_id: &str,
        repair_id: u32,
        source_anchor: Option<[f32; 2]>,
    ) -> Result<BlemishRepairAdoptWire, ServiceError> {
        let (session, doc, revision) = self.current_doc_and_source()?;
        let source_hex = session.source.identity.as_hex();
        let source_size = session.source.effective_size;
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let (entry, _skin_id, person_id) = Self::entry_skin(&doc, entry_id)?;
        if !entry.blemish_repair_ids.contains(&repair_id) {
            return Err(ServiceError::Fault("blemish.not_owned"));
        }
        let segment = doc
            .sampled_repairs
            .clone()
            .ok_or(ServiceError::Fault("blemish.missing"))?;
        let mut item = segment
            .items
            .iter()
            .find_map(|entry| match entry {
                RepairEntry::Sampled(repair) if repair.id == repair_id => Some(repair.clone()),
                _ => None,
            })
            .ok_or(ServiceError::Fault("blemish.missing"))?;
        let covers = Self::load_effective_covers(
            &doc,
            entry_id,
            "skin",
            &archive,
            &source_hex,
            source_size,
        )?;
        let points = target_points(&item.target, item.target_anchor);
        let radius = match &item.target {
            RepairShape::Circle { radius, .. } => *radius,
            _ => 8.0,
        };
        let (source, mode) = if let Some([sx, sy]) = source_anchor {
            if !sx.is_finite() || !sy.is_finite() {
                return Err(ServiceError::Fault("blemish.source_outside"));
            }
            (normalize_point(sx, sy), SourceMode::Manual)
        } else {
            let found =
                find_valid_source(&covers, source_size, &points, item.target_anchor, radius)
                    .ok_or(ServiceError::Fault("blemish.donor_outside"))?;
            (found, SourceMode::Auto)
        };
        let (valid, reason, _, _) =
            check_footprint(&covers, source_size, &points, item.target_anchor, source);
        if !valid {
            return Err(ServiceError::Fault(match reason {
                "target_outside" => "blemish.target_outside",
                "donor_outside" => "blemish.donor_outside",
                _ => "blemish.source_outside",
            }));
        }
        let donor_cover_id =
            self.build_donor_cover(&doc, &source_hex, source_size, revision, &covers)?;
        item.source_anchor = source;
        item.source_mode = mode;
        item.donor_cover = Some(AutoCoverRef {
            object_id: donor_cover_id.clone(),
            develop_prefix: String::new(),
        });
        if item.boundary.is_none() {
            item.boundary = Some(AutoCoverRef {
                object_id: person_id,
                develop_prefix: String::new(),
            });
        }
        let mut updated = segment;
        for entry in &mut updated.items {
            if entry.id() == repair_id {
                *entry = RepairEntry::Sampled(item.clone());
            }
        }
        let (revision_now, changed) =
            self.commit_blemish_patches(&[EditPatch::SampledRepairs(Some(updated))])?;
        Ok(BlemishRepairAdoptWire {
            entry_id: entry_id.to_string(),
            repair_id,
            revision: revision_now,
            changed,
            target_anchor: [item.target_anchor.x, item.target_anchor.y],
            source_anchor: [item.source_anchor.x, item.source_anchor.y],
            donor_cover_id,
        })
    }

    /// V4-17/7：按 ID 删除逐人祛瑕并同步解除人物条目关联（一步可撤销）。
    ///
    /// # Errors
    ///
    /// 条目或修复项不存在、未归属该条目或提交失败。
    pub fn remove_blemish_repair(
        &self,
        entry_id: &str,
        repair_id: u32,
    ) -> Result<BlemishRepairAdoptWire, ServiceError> {
        let (_, doc, _) = self.current_doc_and_source()?;
        let (entry, _, _) = Self::entry_skin(&doc, entry_id)?;
        if !entry.blemish_repair_ids.contains(&repair_id) {
            return Err(ServiceError::Fault("blemish.not_owned"));
        }
        let mut segment = doc
            .sampled_repairs
            .clone()
            .ok_or(ServiceError::Fault("blemish.missing"))?;
        let before = segment.items.len();
        segment.items.retain(|item| item.id() != repair_id);
        if segment.items.len() == before {
            return Err(ServiceError::Fault("blemish.missing"));
        }
        let mut portrait = doc.portrait.clone().unwrap_or_default();
        if let Some(target) = portrait.find_mut(entry_id) {
            target.blemish_repair_ids.retain(|id| *id != repair_id);
        }
        let (revision_now, changed) = self.commit_blemish_patches(&[
            EditPatch::SampledRepairs(Some(segment)),
            EditPatch::Portrait(Some(portrait)),
        ])?;
        Ok(BlemishRepairAdoptWire {
            entry_id: entry_id.to_string(),
            repair_id,
            revision: revision_now,
            changed,
            target_anchor: [0.0, 0.0],
            source_anchor: [0.0, 0.0],
            donor_cover_id: String::new(),
        })
    }

    /// V4-17/7：启停逐人祛瑕；重新启用前核对新保护/邻人下足迹仍有效。
    ///
    /// # Errors
    ///
    /// 条目或修复项不存在、未归属该条目、启用时足迹失效或提交失败。
    pub fn set_blemish_repair_enabled(
        &self,
        entry_id: &str,
        repair_id: u32,
        enabled: bool,
    ) -> Result<BlemishRepairAdoptWire, ServiceError> {
        let (session, doc, _) = self.current_doc_and_source()?;
        let source_hex = session.source.identity.as_hex();
        let source_size = session.source.effective_size;
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let (entry, _, _) = Self::entry_skin(&doc, entry_id)?;
        if !entry.blemish_repair_ids.contains(&repair_id) {
            return Err(ServiceError::Fault("blemish.not_owned"));
        }
        let mut segment = doc
            .sampled_repairs
            .clone()
            .ok_or(ServiceError::Fault("blemish.missing"))?;
        let mut target = None;
        for item in &mut segment.items {
            if let RepairEntry::Sampled(repair) = item
                && repair.id == repair_id
            {
                target = Some(repair.clone());
                break;
            }
        }
        let mut item = target.ok_or(ServiceError::Fault("blemish.missing"))?;
        if enabled {
            let covers = Self::load_effective_covers(
                &doc,
                entry_id,
                "skin",
                &archive,
                &source_hex,
                source_size,
            )?;
            let points = target_points(&item.target, item.target_anchor);
            let (valid, _, _, _) = check_footprint(
                &covers,
                source_size,
                &points,
                item.target_anchor,
                item.source_anchor,
            );
            if !valid {
                return Err(ServiceError::Fault("blemish.protection_invalid"));
            }
        }
        item.enabled = enabled;
        for entry in &mut segment.items {
            if entry.id() == repair_id {
                *entry = RepairEntry::Sampled(item.clone());
            }
        }
        let (revision_now, changed) =
            self.commit_blemish_patches(&[EditPatch::SampledRepairs(Some(segment))])?;
        Ok(BlemishRepairAdoptWire {
            entry_id: entry_id.to_string(),
            repair_id,
            revision: revision_now,
            changed,
            target_anchor: [item.target_anchor.x, item.target_anchor.y],
            source_anchor: [item.source_anchor.x, item.source_anchor.y],
            donor_cover_id: item
                .donor_cover
                .map(|cover| cover.object_id)
                .unwrap_or_default(),
        })
    }
}
