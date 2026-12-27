//! V4-17/5 · 人物与部位覆盖检查、补擦、保护与重算。
//!
//! 有效覆盖用于查看与核对：部位覆盖 ∩ 本人边界，再扣除保护、排除区与邻人交叠；
//! 补擦在既有覆盖上叠加笔迹（含擦除），仍受本人边界与邻人排除约束。重算在保留
//! 原有补擦、软边与保护的前提下按新本人边界重新约束，并在采用前列出受影响的
//! 皮肤、部位、祛瑕与形变引用；归属不清、源网格变化或供体失效时保留旧编辑。

#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "覆盖检查与手绘采样都按有界源网格换算，权重钳到 0..1"
)]

use std::collections::BTreeSet;
use std::sync::Arc;

use lumicraft_core::{
    BrushStroke, CoverageMap, EditDocument, RANGE_GEOMETRY_VERSION, RANGE_OBJECT_SCHEMA_VERSION,
    RangeKind, RangeObjectRef, RepairEntry, RepairShape,
};
use serde::{Deserialize, Serialize};

use crate::archive::{Archive, StoredRangeObject};
use crate::manual_mask_range::RangeConfirmWire;
use crate::mask_overlay::{
    MaskOverlay, MaskOverlayView, MaskOverlayViewSpec, cover_dimensions, cover_samples,
    coverage_overlay, frame_geometry_of, render_view_overlay,
};
use crate::portrait_range::{PortraitStage, StageTarget, temp_object_id};
use crate::{EditorService, ServiceError};

const FEATURE_LABELS: [&str; 9] = [
    "left_eye",
    "right_eye",
    "lips",
    "teeth",
    "hair",
    "brow",
    "eyeshadow",
    "blush",
    "lipstick",
];

/// 重算受影响依赖的一行读数。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PortraitDependencyWire {
    /// 类型：`skin`、`feature`、`shaping`、`repair`。
    pub kind: String,
    pub entry_id: String,
    pub label: String,
    pub object_id: String,
    /// 状态：`rebind`（随新边界更新引用）、`keep`（保持原样）、
    /// `invalid_donor`（供体或目标越出新的有效范围）、`blocked`（不能重绑）。
    pub status: String,
    pub reason: String,
}

/// 重算预览/采用回执：绑定原请求、边界对照与受影响依赖。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PortraitRecomputeWire {
    pub request_id: String,
    pub activation: u64,
    pub revision: u64,
    pub entry_id: String,
    pub part: String,
    pub old_person_object_id: String,
    pub new_person_object_id: String,
    pub same_person: bool,
    pub overlap: f32,
    pub can_adopt: bool,
    pub affected: Vec<PortraitDependencyWire>,
}

struct ResolvedTarget {
    person: String,
    range: Option<String>,
    protection: Option<String>,
    exclude: Option<String>,
}

/// 一项目标的有效覆盖输入。
#[derive(Clone)]
pub(crate) struct EffectiveCovers {
    boundary: CoverageMap,
    range: Option<CoverageMap>,
    protection: Option<CoverageMap>,
    exclude: Option<CoverageMap>,
    neighbors: Vec<CoverageMap>,
}

impl EffectiveCovers {
    pub(crate) fn boundary_weight_at(&self, x: f32, y: f32) -> f32 {
        self.boundary.weight_at(x, y).clamp(0.0, 1.0)
    }

    pub(crate) fn weight_at(&self, x: f32, y: f32) -> f32 {
        let boundary = self.boundary.weight_at(x, y).clamp(0.0, 1.0);
        if boundary <= 0.0 {
            return 0.0;
        }
        let base = self
            .range
            .as_ref()
            .map_or(1.0, |cover| cover.weight_at(x, y).clamp(0.0, 1.0));
        if base <= 0.0 {
            return 0.0;
        }
        let protection = self
            .protection
            .as_ref()
            .map_or(0.0, |cover| cover.weight_at(x, y).clamp(0.0, 1.0));
        let exclude = self
            .exclude
            .as_ref()
            .map_or(0.0, |cover| cover.weight_at(x, y).clamp(0.0, 1.0));
        let neighbor = self
            .neighbors
            .iter()
            .map(|cover| cover.weight_at(x, y).clamp(0.0, 1.0))
            .fold(0.0_f32, f32::max);
        boundary * base * (1.0 - protection) * (1.0 - exclude) * (1.0 - neighbor)
    }

    /// V4-17/10：形变部位在源点的实际位移权重：部位范围 ×(1−保护)×(1−排除)
    /// ×几何权重（径向×方向）×（1−恢复）。与核心成像使用同一组覆盖对象，
    /// 使覆盖检查、作用区叠加与成片位移一致。
    pub(crate) fn shaping_action_weight(
        &self,
        x: f32,
        y: f32,
        geometry_weight: f64,
        restore: f64,
    ) -> f32 {
        let base = self
            .range
            .as_ref()
            .map_or(0.0, |cover| cover.weight_at(x, y).clamp(0.0, 1.0));
        if base <= 0.0 || geometry_weight <= 0.0 {
            return 0.0;
        }
        let protection = self
            .protection
            .as_ref()
            .map_or(0.0, |cover| cover.weight_at(x, y).clamp(0.0, 1.0));
        let exclude = self
            .exclude
            .as_ref()
            .map_or(0.0, |cover| cover.weight_at(x, y).clamp(0.0, 1.0));
        let weight = f64::from(base)
            * (1.0 - f64::from(protection))
            * (1.0 - f64::from(exclude))
            * geometry_weight
            * (1.0 - restore);
        weight.clamp(0.0, 1.0) as f32
    }

    pub(crate) fn support_weight_at(&self, x: f32, y: f32) -> f32 {
        self.range
            .as_ref()
            .map_or(0.0, |cover| cover.weight_at(x, y).clamp(0.0, 1.0))
    }

    pub(crate) fn protect_weight_at(&self, x: f32, y: f32) -> f32 {
        self.protection
            .as_ref()
            .map_or(0.0, |cover| cover.weight_at(x, y).clamp(0.0, 1.0))
    }

    pub(crate) fn exclude_weight_at(&self, x: f32, y: f32) -> f32 {
        self.exclude
            .as_ref()
            .map_or(0.0, |cover| cover.weight_at(x, y).clamp(0.0, 1.0))
    }
}

pub(crate) fn load_range_cover(
    archive: &Archive,
    id: &str,
    source_hex: &str,
    source_size: (u32, u32),
) -> Result<Option<CoverageMap>, ServiceError> {
    let Some(stored) = archive.load_range_object(id)? else {
        return Ok(None);
    };
    let binding = stored
        .binding()
        .map_err(|_| ServiceError::Fault("portrait.range_coverage"))?;
    if binding.reference().source_hex != source_hex
        || binding.reference().source_size != source_size
    {
        return Err(ServiceError::Fault("portrait.range_source"));
    }
    Ok(Some(binding.coverage().clone()))
}

fn load_person_mask_cover(
    archive: &Archive,
    id: &str,
    source_hex: &str,
    source_size: (u32, u32),
) -> Result<Option<CoverageMap>, ServiceError> {
    let Some(stored) = archive.load_person_mask(id)? else {
        return Ok(None);
    };
    let reference = &stored.reference;
    if reference.source_hex != source_hex || reference.source_size != source_size {
        return Err(ServiceError::Fault("portrait.person_source"));
    }
    let key = lumicraft_core::AnalysisRequestKey {
        source_hex: reference.source_hex.clone(),
        develop_key: reference.develop_key.clone(),
        source_size: reference.source_size,
        result_type: lumicraft_core::PERSON_COVERAGE_RESULT_TYPE.to_string(),
        provider_version: reference.provider_version.clone(),
        spec_version: lumicraft_core::ANALYSIS_SPEC_VERSION,
    };
    let coverage = CoverageMap::new(
        key,
        reference.width,
        reference.height,
        reference.rect,
        stored.samples.clone(),
    )
    .map_err(|_| ServiceError::Fault("portrait.person_binding"))?;
    Ok(Some(coverage))
}

/// 读取本人边界覆盖：优先 `auto_person` 范围对象，其次旧人物蒙版对象。
pub(crate) fn load_person_boundary(
    archive: &Archive,
    id: &str,
    source_hex: &str,
    source_size: (u32, u32),
) -> Result<CoverageMap, ServiceError> {
    if id.is_empty() {
        return Err(ServiceError::Fault("portrait.person_missing"));
    }
    if let Some(coverage) = load_range_cover(archive, id, source_hex, source_size)? {
        return Ok(coverage);
    }
    if let Some(coverage) = load_person_mask_cover(archive, id, source_hex, source_size)? {
        return Ok(coverage);
    }
    Err(ServiceError::Fault("portrait.person_missing"))
}

fn resolve_target(
    doc: &EditDocument,
    entry_id: &str,
    part: &str,
) -> Result<ResolvedTarget, ServiceError> {
    if let Some(entry) = doc.portrait.as_ref().and_then(|seg| seg.find(entry_id)) {
        let (range, protection) = match part {
            "person" => (None, entry.protection_object_id.clone()),
            "skin" => (
                entry.skin_object_id.clone(),
                entry.protection_object_id.clone(),
            ),
            label => (
                crate::portrait_features::item_range(entry, label, false).map(str::to_string),
                crate::portrait_features::item_range(entry, label, true).map(str::to_string),
            ),
        };
        return Ok(ResolvedTarget {
            person: entry.person_object_id.clone(),
            range,
            protection,
            exclude: None,
        });
    }
    if let Some(entry) = doc.refine.as_ref().and_then(|refine| {
        refine
            .shaping
            .entries
            .iter()
            .find(|e| e.entry_id == entry_id)
    }) {
        let part_id = part.strip_prefix("shaping:").unwrap_or(part);
        let body = entry
            .parts
            .iter()
            .find(|p| p.part_id == part_id)
            .ok_or(ServiceError::Fault("portrait.part_missing"))?;
        return Ok(ResolvedTarget {
            person: entry.person_object_id.clone(),
            range: body.range_object_id.clone(),
            protection: body.protect_object_id.clone(),
            exclude: body.exclude_object_id.clone(),
        });
    }
    Err(ServiceError::Fault("portrait.entry_missing"))
}

pub(crate) fn neighbor_boundary_ids(doc: &EditDocument, own_person: &str) -> Vec<String> {
    let mut ids = BTreeSet::new();
    if let Some(segment) = doc.portrait.as_ref() {
        for entry in &segment.entries {
            if !entry.person_object_id.is_empty() && entry.person_object_id != own_person {
                ids.insert(entry.person_object_id.clone());
            }
        }
    }
    if let Some(refine) = doc.refine.as_ref() {
        for entry in &refine.shaping.entries {
            if !entry.person_object_id.is_empty() && entry.person_object_id != own_person {
                ids.insert(entry.person_object_id.clone());
            }
        }
    }
    ids.into_iter().collect()
}

pub(crate) fn load_neighbors(
    archive: &Archive,
    doc: &EditDocument,
    own_person: &str,
    source_hex: &str,
    source_size: (u32, u32),
) -> Vec<CoverageMap> {
    neighbor_boundary_ids(doc, own_person)
        .into_iter()
        .filter_map(|id| load_person_boundary(archive, &id, source_hex, source_size).ok())
        .collect()
}

pub(crate) fn optional_cover(
    archive: &Archive,
    id: Option<&str>,
    source_hex: &str,
    source_size: (u32, u32),
) -> Result<Option<CoverageMap>, ServiceError> {
    let Some(id) = id.filter(|id| !id.is_empty()) else {
        return Ok(None);
    };
    let cover = load_range_cover(archive, id, source_hex, source_size)?
        .ok_or(ServiceError::Fault("portrait.range_missing"))?;
    Ok(Some(cover))
}

impl EditorService {
    pub(crate) fn load_effective_covers(
        doc: &EditDocument,
        entry_id: &str,
        part: &str,
        archive: &Archive,
        source_hex: &str,
        source_size: (u32, u32),
    ) -> Result<EffectiveCovers, ServiceError> {
        let target = resolve_target(doc, entry_id, part)?;
        let boundary = load_person_boundary(archive, &target.person, source_hex, source_size)?;
        let range = optional_cover(archive, target.range.as_deref(), source_hex, source_size)?;
        let protection = optional_cover(
            archive,
            target.protection.as_deref(),
            source_hex,
            source_size,
        )?;
        let exclude = optional_cover(archive, target.exclude.as_deref(), source_hex, source_size)?;
        let neighbors = load_neighbors(archive, doc, &target.person, source_hex, source_size);
        Ok(EffectiveCovers {
            boundary,
            range,
            protection,
            exclude,
            neighbors,
        })
    }

    /// 以替换后的保护覆盖求有效覆盖（补画保护前核对已有取样是否失效）。
    pub(crate) fn effective_covers_with_protection(
        doc: &EditDocument,
        entry_id: &str,
        archive: &Archive,
        source_hex: &str,
        source_size: (u32, u32),
        protection: Option<CoverageMap>,
    ) -> Result<EffectiveCovers, ServiceError> {
        let mut covers =
            Self::load_effective_covers(doc, entry_id, "skin", archive, source_hex, source_size)?;
        covers.protection = protection;
        Ok(covers)
    }

    pub(crate) fn current_doc_and_source(
        &self,
    ) -> Result<(Arc<crate::Session>, EditDocument, u64), ServiceError> {
        let state = crate::lock(&self.state)?;
        let session = Arc::clone(state.session.as_ref().ok_or(ServiceError::NoSession)?);
        let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
        let doc = ledger.draft().unwrap_or_else(|| ledger.confirmed()).clone();
        Ok((session, doc, ledger.revision()))
    }

    /// V4-17/5：查看某条人物/部位的有效覆盖权重（源坐标，只读）。
    ///
    /// # Errors
    ///
    /// 无会话、条目/部位不存在、本人边界或引用对象缺失/来源不符。
    pub fn portrait_effective_weight(
        &self,
        entry_id: &str,
        part: &str,
        x: f32,
        y: f32,
    ) -> Result<f32, ServiceError> {
        let (session, doc, _) = self.current_doc_and_source()?;
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let covers = Self::load_effective_covers(
            &doc,
            entry_id,
            part,
            &archive,
            &session.source.identity.as_hex(),
            session.source.effective_size,
        )?;
        Ok(covers.weight_at(x, y).clamp(0.0, 1.0))
    }

    /// V4-17/5：生成有效覆盖检查图（源网格；灰度=权重，color=青色叠加）。
    ///
    /// # Errors
    ///
    /// 无会话、条目/部位不存在、本人边界或引用对象缺失/来源不符。
    pub fn portrait_effective_overlay(
        &self,
        entry_id: &str,
        part: &str,
        mode: &str,
    ) -> Result<MaskOverlay, ServiceError> {
        let (session, doc, _) = self.current_doc_and_source()?;
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let source_hex = session.source.identity.as_hex();
        let source_size = session.source.effective_size;
        let covers =
            Self::load_effective_covers(&doc, entry_id, part, &archive, &source_hex, source_size)?;
        Ok(coverage_overlay(source_size, mode, |x, y| {
            covers.weight_at(x, y)
        }))
    }

    /// V4-17/5：按呈现帧的可见网格（裁切/翻转/透视/液化逆映射）渲染有效覆盖视图。
    ///
    /// 留白与源外透明；激活或修订变化、网格越界一律拒绝，避免旧映射贴到新帧。
    ///
    /// # Errors
    ///
    /// 无会话、激活/修订不符、几何或形变不可用、目标缺失或预算不足。
    #[allow(
        clippy::too_many_lines,
        reason = "覆盖视图需在同一处核对帧身份、几何、形变与有效覆盖"
    )]
    pub fn portrait_overlay_view(
        &self,
        entry_id: &str,
        part: &str,
        spec: &MaskOverlayViewSpec,
    ) -> Result<MaskOverlayView, ServiceError> {
        let (source_size, snapshot, doc) = {
            let state = crate::batch_export::lock(&self.state)?;
            let session = state.session.as_ref().ok_or(ServiceError::NoSession)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if state.activation_id != spec.activation || ledger.revision() != spec.revision {
                return Err(ServiceError::Stale("portrait.view_revision"));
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
        let covers =
            Self::load_effective_covers(&doc, entry_id, part, &archive, &source_hex, source_size)?;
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
        let (rgba, width, height) = render_view_overlay(
            &geometry,
            deform.is_effective().then_some(&deform),
            source_size,
            spec,
            gray,
            |x, y| covers.weight_at(x, y),
        )?;
        {
            let state = crate::batch_export::lock(&self.state)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if state.activation_id != spec.activation || ledger.revision() != spec.revision {
                return Err(ServiceError::Stale("portrait.view_revision"));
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

    /// V4-17/5：在既有范围覆盖上补画或擦除笔迹，并可选扣除本人边界外与邻人交叠。
    ///
    /// 保护笔迹不裁剪；非保护笔迹始终限制在核对过的本人边界内并扣除邻人交叠。
    ///
    /// # Errors
    ///
    /// 笔迹非法、条目/部位不存在、旧范围缺失/来源不符、无会话或档库写失败。
    #[allow(
        clippy::too_many_lines,
        reason = "补擦/保护需在同一处核对旧覆盖、边界、邻人与祛瑕依赖"
    )]
    pub fn paint_portrait_range(
        &self,
        entry_id: &str,
        part: &str,
        protection: bool,
        strokes: &[BrushStroke],
    ) -> Result<RangeConfirmWire, ServiceError> {
        if strokes.is_empty() {
            return Err(ServiceError::Fault("portrait.stroke_empty"));
        }
        for stroke in strokes {
            stroke
                .validate()
                .map_err(|_| ServiceError::Fault("portrait.stroke"))?;
        }
        let (session, doc, revision) = self.current_doc_and_source()?;
        let source_hex = session.source.identity.as_hex();
        let source_size = session.source.effective_size;
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let target = resolve_target(&doc, entry_id, part)?;
        let old_id = if protection {
            match part {
                "protection" | "skin" => target.protection.clone(),
                label => {
                    let label = label.strip_prefix("protection:").unwrap_or(label);
                    let entry = doc
                        .portrait
                        .as_ref()
                        .and_then(|seg| seg.find(entry_id))
                        .ok_or(ServiceError::Fault("portrait.entry_missing"))?;
                    crate::portrait_features::item_range(entry, label, true).map(str::to_string)
                }
            }
        } else {
            if part == "person" {
                return Err(ServiceError::Fault("portrait.part_invalid"));
            }
            target.range.clone()
        };
        if !protection && old_id.is_none() {
            return Err(ServiceError::Fault("portrait.range_missing"));
        }
        let old = optional_cover(&archive, old_id.as_deref(), &source_hex, source_size)?;
        let boundary = if protection {
            None
        } else {
            load_person_boundary(&archive, &target.person, &source_hex, source_size).ok()
        };
        let neighbors = if protection {
            Vec::new()
        } else {
            load_neighbors(&archive, &doc, &target.person, &source_hex, source_size)
        };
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
            if let Some(boundary) = boundary.as_ref() {
                weight *= boundary.weight_at(x, y).clamp(0.0, 1.0);
                let neighbor = neighbors
                    .iter()
                    .map(|cover| cover.weight_at(x, y).clamp(0.0, 1.0))
                    .fold(0.0_f32, f32::max);
                weight *= 1.0 - neighbor;
            }
            weight.clamp(0.0, 1.0)
        });
        let snapshot = lumicraft_io::snapshot_with_document(&session.source, &doc, revision);
        // V4-17/7：补画保护前核对已归属且启用的祛瑕项；失效时先要求换源或停用。
        if protection
            && matches!(part, "protection" | "skin")
            && doc
                .portrait
                .as_ref()
                .is_some_and(|segment| segment.find(entry_id).is_some())
        {
            let cover = crate::blemish_repair::coverage_from_samples(
                &source_hex,
                source_size,
                width,
                height,
                samples.clone().into(),
            )?;
            let covers = Self::effective_covers_with_protection(
                &doc,
                entry_id,
                &archive,
                &source_hex,
                source_size,
                Some(cover),
            )?;
            crate::blemish_repair::validate_blemish_repairs_with_covers(
                &doc,
                entry_id,
                source_size,
                &covers,
            )?;
        }
        self.store_frozen_cover(
            if protection {
                "portrait-protect-"
            } else {
                "portrait-range-"
            },
            &snapshot,
            source_size,
            (width, height),
            samples,
        )
    }

    /// V4-17/5：按暂存的新本人边界重算所选部位，保留既有补擦/软边/保护并重新约束。
    ///
    /// 新边界须已暂存在同一请求中（`stage_portrait_person_candidate` 或手绘）；
    /// 本方法只生成新部位候选与受影响依赖清单，不写当前修订。
    ///
    /// # Errors
    ///
    /// 无暂存新边界、条目/部位不存在、旧范围缺失、源网格不符或预算不足。
    #[allow(
        clippy::too_many_lines,
        reason = "重算需在同一处读取新旧边界、旧部位覆盖、保护与邻人并生成候选"
    )]
    #[allow(clippy::similar_names, reason = "暂存槽与状态锁在同一段读取中并列")]
    pub fn stage_portrait_recompute(
        &self,
        request_id: &str,
        activation: u64,
        revision: u64,
        entry_id: &str,
        part: &str,
    ) -> Result<PortraitRecomputeWire, ServiceError> {
        if request_id.is_empty() {
            return Err(ServiceError::Fault("portrait.request_id"));
        }
        let (source_hex, source_size) = self.verify_stage_context(activation, revision)?;
        let (stage, doc) = {
            let state = crate::lock(&self.state)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            let doc = ledger.confirmed().clone();
            let slot = crate::lock(&self.portrait_stage)?;
            let stage = slot
                .stages
                .iter()
                .rev()
                .find(|stage| {
                    stage.request_id == request_id
                        && stage.activation == activation
                        && stage.revision == revision
                })
                .cloned()
                .ok_or(ServiceError::Stale("portrait.stage"))?;
            (stage, doc)
        };
        let new_person = stage
            .objects
            .iter()
            .find(|object| object.role == "person")
            .cloned()
            .ok_or(ServiceError::Fault("portrait.recompute_person"))?;
        if new_person.stored.reference.source_hex != source_hex
            || new_person.stored.reference.source_size != source_size
        {
            return Err(ServiceError::Fault("portrait.recompute_source"));
        }
        let new_binding = new_person
            .stored
            .binding()
            .map_err(|_| ServiceError::Fault("portrait.person_binding"))?;
        let entry = doc
            .portrait
            .as_ref()
            .and_then(|segment| segment.find(entry_id))
            .ok_or(ServiceError::Fault("portrait.entry_missing"))?;
        let old_person_id = entry.person_object_id.clone();
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let old_boundary =
            load_person_boundary(&archive, &old_person_id, &source_hex, source_size)?;
        let target = resolve_target(&doc, entry_id, part)?;
        let old_range_id = target
            .range
            .as_deref()
            .ok_or(ServiceError::Fault("portrait.range_missing"))?;
        let old_range = load_range_cover(&archive, old_range_id, &source_hex, source_size)?
            .ok_or(ServiceError::Fault("portrait.range_missing"))?;
        let protection = optional_cover(
            &archive,
            target.protection.as_deref(),
            &source_hex,
            source_size,
        )?;
        let neighbors = load_neighbors(&archive, &doc, &old_person_id, &source_hex, source_size);
        let (sw, sh) = source_size;
        let (width, height) = cover_dimensions(sw, sh);
        let _lease = self.budget.try_acquire(
            crate::budget::BudgetKind::External,
            u64::from(width) * u64::from(height) * 4,
        )?;
        let new_boundary = new_binding.coverage();
        let samples = cover_samples(sw, sh, width, height, |x, y| {
            let base = old_range.weight_at(x, y).clamp(0.0, 1.0);
            let boundary = new_boundary.weight_at(x, y).clamp(0.0, 1.0);
            let protect = protection
                .as_ref()
                .map_or(0.0, |cover| cover.weight_at(x, y).clamp(0.0, 1.0));
            let neighbor = neighbors
                .iter()
                .map(|cover| cover.weight_at(x, y).clamp(0.0, 1.0))
                .fold(0.0_f32, f32::max);
            (base * boundary * (1.0 - protect) * (1.0 - neighbor)).clamp(0.0, 1.0)
        });
        let role = if part == "skin" { "skin" } else { "part" };
        let mut reference = RangeObjectRef {
            object_id: temp_object_id(role),
            kind: RangeKind::Luminance,
            schema: RANGE_OBJECT_SCHEMA_VERSION,
            source_hex: source_hex.clone(),
            source_size,
            rect: lumicraft_core::CoverageRect {
                x0: 0,
                y0: 0,
                x1: sw,
                y1: sh,
            },
            width,
            height,
            content_id: String::new(),
            geometry_interpretation: RANGE_GEOMETRY_VERSION,
            object_version: lumicraft_core::LUMINANCE_RANGE_RULE_VERSION,
        };
        let samples: Arc<[f32]> = samples.into();
        let coverage =
            lumicraft_core::build_range_coverage(&reference, width, height, Arc::clone(&samples))
                .map_err(|_| ServiceError::Fault("portrait.coverage"))?;
        reference.content_id = coverage.content_id().to_string();
        let stored = StoredRangeObject { reference, samples };
        let target_spec = StageTarget {
            request_id,
            activation,
            revision,
            entry_id,
            person_object_id: "",
            part,
        };
        self.put_stage_object(&target_spec, role, stored, String::new())?;
        let updated = {
            let mut slot = crate::lock(&self.portrait_stage)?;
            let stage = slot
                .stages
                .iter_mut()
                .rev()
                .find(|stage| stage.request_id == request_id && stage.activation == activation)
                .ok_or(ServiceError::Stale("portrait.stage"))?;
            stage.recompute = true;
            stage.old_person_object_id = old_person_id;
            stage.clone()
        };
        let _ = old_boundary;
        self.build_portrait_recompute_wire(&updated, &doc)
    }

    /// V4-17/5：读取当前重算候选的边界对照与受影响依赖（不改编辑）。
    ///
    /// # Errors
    ///
    /// 无重算暂存候选、条目/部位缺失、边界或引用对象不可用。
    #[allow(clippy::similar_names, reason = "暂存槽与状态锁在同一段读取中并列")]
    pub fn portrait_recompute_preview(
        &self,
        request_id: &str,
        activation: u64,
    ) -> Result<PortraitRecomputeWire, ServiceError> {
        let (stage, doc) = {
            let state = crate::lock(&self.state)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            let doc = ledger.confirmed().clone();
            let slot = crate::lock(&self.portrait_stage)?;
            let stage = slot
                .stages
                .iter()
                .rev()
                .find(|stage| {
                    stage.request_id == request_id
                        && stage.activation == activation
                        && stage.recompute
                })
                .cloned()
                .ok_or(ServiceError::Stale("portrait.recompute"))?;
            (stage, doc)
        };
        self.build_portrait_recompute_wire(&stage, &doc)
    }

    /// 组装重算回执：新旧边界交叠、受影响引用与供体有效性。
    #[allow(
        clippy::too_many_lines,
        reason = "受影响依赖需逐类汇总并与新有效范围逐点核对，集中一处便于对照设计"
    )]
    pub(crate) fn build_portrait_recompute_wire(
        &self,
        stage: &PortraitStage,
        doc: &EditDocument,
    ) -> Result<PortraitRecomputeWire, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let source_hex = stage.source_hex.clone();
        let source_size = stage.source_size;
        let new_person = stage
            .objects
            .iter()
            .find(|object| object.role == "person")
            .ok_or(ServiceError::Fault("portrait.recompute_person"))?;
        let new_binding = new_person
            .stored
            .binding()
            .map_err(|_| ServiceError::Fault("portrait.person_binding"))?;
        let new_boundary = new_binding.coverage();
        let old_boundary = load_person_boundary(
            &archive,
            &stage.old_person_object_id,
            &source_hex,
            source_size,
        )?;
        let (sw, sh) = source_size;
        let mut min_sum = 0.0_f64;
        let mut max_sum = 0.0_f64;
        let grid = 64_u32;
        for gy in 0..grid {
            for gx in 0..grid {
                let x = (gx as f32 + 0.5) / grid as f32 * sw as f32;
                let y = (gy as f32 + 0.5) / grid as f32 * sh as f32;
                let a = old_boundary.weight_at(x, y).clamp(0.0, 1.0);
                let b = new_boundary.weight_at(x, y).clamp(0.0, 1.0);
                min_sum += f64::from(a.min(b));
                max_sum += f64::from(a.max(b));
            }
        }
        let overlap = if max_sum > 0.0 {
            (min_sum / max_sum) as f32
        } else {
            0.0
        };
        let same_person = overlap >= 0.5;
        let entry = doc
            .portrait
            .as_ref()
            .and_then(|segment| segment.find(&stage.entry_id))
            .ok_or(ServiceError::Fault("portrait.entry_missing"))?;
        let target = resolve_target(doc, &stage.entry_id, &stage.part)?;
        let protection = optional_cover(
            &archive,
            target.protection.as_deref(),
            &source_hex,
            source_size,
        )?;
        let neighbors = load_neighbors(
            &archive,
            doc,
            &stage.old_person_object_id,
            &source_hex,
            source_size,
        );
        let effective = |x: f32, y: f32| -> f32 {
            let boundary = new_boundary.weight_at(x, y).clamp(0.0, 1.0);
            let protect = protection
                .as_ref()
                .map_or(0.0, |cover| cover.weight_at(x, y).clamp(0.0, 1.0));
            let neighbor = neighbors
                .iter()
                .map(|cover| cover.weight_at(x, y).clamp(0.0, 1.0))
                .fold(0.0_f32, f32::max);
            (boundary * (1.0 - protect) * (1.0 - neighbor)).clamp(0.0, 1.0)
        };
        let old_skin_id = entry.skin_object_id.clone().unwrap_or_default();
        let old_skin = if old_skin_id.is_empty() {
            None
        } else {
            load_range_cover(&archive, &old_skin_id, &source_hex, source_size)?
        };
        let new_skin_weight = |x: f32, y: f32| -> f32 {
            let skin = old_skin
                .as_ref()
                .map_or(1.0, |cover| cover.weight_at(x, y).clamp(0.0, 1.0));
            skin * effective(x, y)
        };
        let status = if same_person { "rebind" } else { "blocked" };
        let reason = if same_person { "" } else { "ambiguous" };
        let mut affected = Vec::new();
        let mut blocked = !same_person;
        if !old_skin_id.is_empty() {
            affected.push(PortraitDependencyWire {
                kind: "skin".to_string(),
                entry_id: entry.entry_id.clone(),
                label: "skin".to_string(),
                object_id: old_skin_id.clone(),
                status: status.to_string(),
                reason: reason.to_string(),
            });
        }
        for label in FEATURE_LABELS {
            if let Some(object_id) = crate::portrait_features::item_range(entry, label, false) {
                affected.push(PortraitDependencyWire {
                    kind: "feature".to_string(),
                    entry_id: entry.entry_id.clone(),
                    label: label.to_string(),
                    object_id: object_id.to_string(),
                    status: status.to_string(),
                    reason: reason.to_string(),
                });
            }
        }
        if let Some(refine) = doc.refine.as_ref() {
            for shaping in &refine.shaping.entries {
                if shaping.person_object_id != stage.old_person_object_id {
                    continue;
                }
                for part in &shaping.parts {
                    if part.range_object_id.is_none() && part.geometry.is_none() {
                        continue;
                    }
                    affected.push(PortraitDependencyWire {
                        kind: "shaping".to_string(),
                        entry_id: shaping.entry_id.clone(),
                        label: part.part_id.clone(),
                        object_id: part.range_object_id.clone().unwrap_or_default(),
                        status: status.to_string(),
                        reason: reason.to_string(),
                    });
                }
            }
        }
        if let Some(repairs) = doc.sampled_repairs.as_ref() {
            for item in &repairs.items {
                let RepairEntry::Sampled(repair) = item else {
                    continue;
                };
                let boundary_ref = repair
                    .boundary
                    .as_ref()
                    .is_some_and(|cover| cover.object_id == stage.old_person_object_id);
                let donor_ref = !old_skin_id.is_empty()
                    && (repair
                        .donor_cover
                        .as_ref()
                        .is_some_and(|cover| cover.object_id == old_skin_id)
                        || repair.range_refs.iter().any(|id| id == &old_skin_id));
                if !boundary_ref && !donor_ref {
                    continue;
                }
                if !same_person {
                    affected.push(PortraitDependencyWire {
                        kind: "repair".to_string(),
                        entry_id: entry.entry_id.clone(),
                        label: repair.id.to_string(),
                        object_id: old_skin_id.clone(),
                        status: "blocked".to_string(),
                        reason: "ambiguous".to_string(),
                    });
                    continue;
                }
                if !repair.enabled {
                    affected.push(PortraitDependencyWire {
                        kind: "repair".to_string(),
                        entry_id: entry.entry_id.clone(),
                        label: repair.id.to_string(),
                        object_id: old_skin_id.clone(),
                        status: "keep".to_string(),
                        reason: "disabled".to_string(),
                    });
                    continue;
                }
                let mut points = vec![repair.target_anchor, repair.source_anchor];
                match &repair.target {
                    RepairShape::Circle { center, radius, .. } => {
                        let r = *radius;
                        points.extend([
                            *center,
                            lumicraft_core::GradientEnd {
                                x: center.x + r,
                                y: center.y,
                            },
                            lumicraft_core::GradientEnd {
                                x: center.x - r,
                                y: center.y,
                            },
                            lumicraft_core::GradientEnd {
                                x: center.x,
                                y: center.y + r,
                            },
                            lumicraft_core::GradientEnd {
                                x: center.x,
                                y: center.y - r,
                            },
                        ]);
                    }
                    RepairShape::Brush { strokes } => {
                        for stroke in strokes.iter().take(4) {
                            for path in stroke.paths.iter().take(2) {
                                points.extend(path.iter().take(16).copied());
                            }
                        }
                    }
                    RepairShape::Area { .. } => {}
                }
                let valid = points
                    .iter()
                    .all(|point| new_skin_weight(point.x, point.y) > 0.05);
                if valid {
                    affected.push(PortraitDependencyWire {
                        kind: "repair".to_string(),
                        entry_id: entry.entry_id.clone(),
                        label: repair.id.to_string(),
                        object_id: old_skin_id.clone(),
                        status: "rebind".to_string(),
                        reason: String::new(),
                    });
                } else {
                    blocked = true;
                    affected.push(PortraitDependencyWire {
                        kind: "repair".to_string(),
                        entry_id: entry.entry_id.clone(),
                        label: repair.id.to_string(),
                        object_id: old_skin_id.clone(),
                        status: "invalid_donor".to_string(),
                        reason: "footprint".to_string(),
                    });
                }
            }
        }
        Ok(PortraitRecomputeWire {
            request_id: stage.request_id.clone(),
            activation: stage.activation,
            revision: stage.revision,
            entry_id: stage.entry_id.clone(),
            part: stage.part.clone(),
            old_person_object_id: stage.old_person_object_id.clone(),
            new_person_object_id: new_person.stored.reference.object_id.clone(),
            same_person,
            overlap,
            can_adopt: same_person && !blocked,
            affected,
        })
    }
}
