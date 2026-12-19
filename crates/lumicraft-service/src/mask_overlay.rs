//! V3-11 · 蒙版权重覆盖预览（显示用）。
//!
//! 从当前草稿的命名蒙版段编译 `CompiledMasks`，把最终有效覆盖权重渲染成一张
//! 有界 RGBA 网格，供右栏「黑白蒙版／彩色叠加」检查软边。只调用与成像同一个
//! `CompiledMasks::weight_at` 求值器，绝不引入第二套覆盖语义；不参与成像或导出。

#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::many_single_char_names,
    reason = "显示用网格取样：源尺寸/网格比例有界，权重已钳到 0..1，cast 安全；单字母为仿射矩阵惯用名"
)]

use crate::archive::StoredRangeObject;
use crate::manual_mask_range::RangeConfirmWire;
use lumicraft_core::{
    CompiledMasks, CoverageRect, RANGE_GEOMETRY_VERSION, RANGE_OBJECT_SCHEMA_VERSION, RangeKind,
    RangeObjectRef,
};

use crate::EditorService;
use crate::error::ServiceError;

/// 覆盖预览网格上限（源像素坐标空间里的取样分辨率，独立于成片尺寸）。
const MAX_GRID: u32 = 512;

/// 权重覆盖预览结果：紧凑 RGBA + 网格尺寸，供前端按 S→可见映射贴到画布。
#[derive(Debug, Clone, serde::Serialize)]
pub struct MaskOverlay {
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, serde::Serialize)]
pub struct MaskCoverageComparison {
    pub before: MaskOverlay,
    pub after: MaskOverlay,
}

impl EditorService {
    /// Compare the selected mask with a proposed automatic component in memory.
    ///
    /// # Errors
    /// The baseline or candidate changed, or a range dependency is unavailable.
    pub fn preview_auto_mask_composition(
        &self,
        selection: lumicraft_core::AutoSelectKind,
        seen: &str,
        mask: lumicraft_core::ManualMask,
        activation: u64,
        revision: u64,
    ) -> Result<MaskCoverageComparison, ServiceError> {
        let (staged, develop) =
            self.prepare_auto_range(selection, Some(seen), "preview-auto-range".into())?;
        self.preview_mask_composition(mask, &staged, &develop, activation, revision)
    }

    /// Compare a proposed depth band with the current final coverage.
    ///
    /// # Errors
    /// The baseline or depth candidate changed, or the band cannot produce a valid range.
    pub fn preview_depth_mask_composition(
        &self,
        rule: lumicraft_core::DepthBandRule,
        seen: &str,
        mask: lumicraft_core::ManualMask,
        activation: u64,
        revision: u64,
    ) -> Result<MaskCoverageComparison, ServiceError> {
        let (staged, develop) =
            self.prepare_depth_range(rule, Some(seen), "preview-auto-range".into())?;
        self.preview_mask_composition(mask, &staged, &develop, activation, revision)
    }

    fn preview_mask_composition(
        &self,
        mut mask: lumicraft_core::ManualMask,
        staged: &StoredRangeObject,
        develop: &str,
        activation: u64,
        revision: u64,
    ) -> Result<MaskCoverageComparison, ServiceError> {
        for component in &mut mask.components {
            if let lumicraft_core::ComponentGeometry::Automatic {
                object_id,
                develop_prefix,
                ..
            } = &mut component.geometry
                && *object_id == staged.reference.object_id
            {
                develop.clone_into(develop_prefix);
            }
        }
        let (mut snapshot, size) = {
            let state = crate::lock(&self.state)?;
            let session = state.session.as_ref().ok_or(ServiceError::NoSession)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if state.activation_id != activation || ledger.revision() != revision {
                return Err(ServiceError::Stale("mask.preview"));
            }
            (
                lumicraft_io::snapshot_with_document(
                    &session.source,
                    ledger.draft().unwrap_or_else(|| ledger.confirmed()),
                    revision,
                ),
                session.source.effective_size,
            )
        };
        snapshot.sampled_repairs = None;
        snapshot.manual_masks = snapshot.manual_masks.and_then(|segment| {
            segment
                .masks
                .into_iter()
                .find(|previous| previous.id == mask.id)
                .map(|previous| lumicraft_core::ManualMaskSegment::new(vec![previous]))
        });
        let before = self.preview_selected_coverage(&snapshot, size, &[])?;
        let proposed = lumicraft_core::ManualMaskSegment::new(vec![mask]);
        proposed
            .validate(size, snapshot.source_kind)
            .map_err(|_| ServiceError::Fault("mask.preview_invalid"))?;
        snapshot.manual_masks = Some(proposed);
        let after =
            self.preview_selected_coverage(&snapshot, size, std::slice::from_ref(staged))?;
        Ok(MaskCoverageComparison { before, after })
    }

    pub(crate) fn preview_selected_coverage(
        &self,
        snapshot: &lumicraft_core::ImagingSnapshot,
        size: (u32, u32),
        staged: &[StoredRangeObject],
    ) -> Result<MaskOverlay, ServiceError> {
        let objects =
            crate::manual_mask_range::resolve_range_attachments_with(self, snapshot, size, staged)?;
        let bindings: Vec<_> = objects.iter().map(lumicraft_core::range_binding).collect();
        let compiled = CompiledMasks::compile(snapshot.manual_masks.as_ref(), &bindings);
        Ok(coverage_overlay(size, "gray", |x, y| {
            compiled.final_weight_at(x, y)
        }))
    }

    /// Freeze the selected mask's final weights for a repair target or protection.
    ///
    /// # Errors
    /// The selected mask has no live coverage or one of its dependencies cannot be read.
    pub fn freeze_mask_for_repair(&self, id: u32) -> Result<RangeConfirmWire, ServiceError> {
        let (snapshot, (sw, sh)) = {
            let state = crate::lock(&self.state)?;
            let session = state.session.as_ref().ok_or(ServiceError::NoSession)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            (
                lumicraft_io::snapshot_with_document(
                    &session.source,
                    ledger.confirmed(),
                    ledger.revision(),
                ),
                session.source.effective_size,
            )
        };
        let mut snapshot = snapshot;
        let mask = snapshot
            .manual_masks
            .as_ref()
            .and_then(|segment| {
                segment
                    .masks
                    .iter()
                    .find(|mask| mask.id == id && mask.is_effective())
            })
            .cloned()
            .ok_or(ServiceError::Fault("repair.mask_unavailable"))?;
        snapshot.manual_masks = Some(lumicraft_core::ManualMaskSegment::new(vec![mask]));
        snapshot.sampled_repairs = None;
        let ranges = crate::manual_mask_range::resolve_range_bindings(self, &snapshot, (sw, sh))?;
        let compiled = CompiledMasks::compile(snapshot.manual_masks.as_ref(), &ranges);
        let (width, height) = cover_dimensions(sw, sh);
        let _lease = self.budget.try_acquire(
            crate::budget::BudgetKind::External,
            u64::from(width) * u64::from(height) * 4,
        )?;
        let samples = cover_samples(sw, sh, width, height, |x, y| compiled.weight_at(0, x, y));
        if samples.iter().all(|&v| v == 0.0) {
            return Err(ServiceError::Fault("repair.mask_empty"));
        }
        self.store_frozen_cover(
            "repair-mask-",
            &snapshot,
            (sw, sh),
            (width, height),
            samples,
        )
    }

    /// Paint or erase an independent final protection raster on the selected mask.
    ///
    /// # Errors
    /// Invalid stroke, stale mask, missing dependency, insufficient budget or archive write failure.
    pub fn paint_mask_protection(
        &self,
        id: u32,
        stroke: &lumicraft_core::BrushStroke,
        activation: u64,
    ) -> Result<Option<RangeConfirmWire>, ServiceError> {
        stroke
            .validate()
            .map_err(|_| ServiceError::Fault("mask.protection_stroke"))?;
        let (snapshot, (sw, sh)) = {
            let state = crate::lock(&self.state)?;
            if state.activation_id != activation {
                return Err(ServiceError::Stale("activation"));
            }
            let session = state.session.as_ref().ok_or(ServiceError::NoSession)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            (
                lumicraft_io::snapshot_with_document(
                    &session.source,
                    ledger.confirmed(),
                    ledger.revision(),
                ),
                session.source.effective_size,
            )
        };
        let mask = snapshot
            .manual_masks
            .as_ref()
            .and_then(|segment| segment.masks.iter().find(|mask| mask.id == id))
            .ok_or(ServiceError::Fault("mask.protection_target"))?;
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let old = mask
            .protection
            .as_ref()
            .map(|reference| {
                let stored = archive
                    .load_range_object(&reference.object_id)?
                    .ok_or(ServiceError::Fault("mask.protection_missing"))?;
                if stored.reference.source_hex != snapshot.source.as_hex()
                    || stored.reference.source_size != (sw, sh)
                {
                    return Err(ServiceError::Stale("mask.protection_source"));
                }
                stored
                    .binding()
                    .map_err(|_| ServiceError::Fault("mask.protection_coverage"))
            })
            .transpose()?;
        let old = old.as_ref().map(lumicraft_core::range_binding);
        let (width, height) = cover_dimensions(sw, sh);
        let _lease = self.budget.try_acquire(
            crate::budget::BudgetKind::External,
            u64::from(width) * u64::from(height) * 4,
        )?;
        let samples = cover_samples(sw, sh, width, height, |x, y| {
            let weight = old
                .as_ref()
                .map_or(0.0, |binding| binding.coverage.weight_at(x, y));
            lumicraft_core::local::compose_strokes_from(weight, std::slice::from_ref(stroke), x, y)
        });
        if samples.iter().all(|&v| v == 0.0) {
            return Ok(None);
        }
        self.store_frozen_cover(
            "mask-protect-",
            &snapshot,
            (sw, sh),
            (width, height),
            samples,
        )
        .map(Some)
    }

    fn store_frozen_cover(
        &self,
        prefix: &str,
        snapshot: &lumicraft_core::ImagingSnapshot,
        (sw, sh): (u32, u32),
        (width, height): (u32, u32),
        samples: Vec<f32>,
    ) -> Result<RangeConfirmWire, ServiceError> {
        let mut reference = RangeObjectRef {
            object_id: crate::archive::new_id(prefix),
            // Fixed scalar coverage has the same storage and semantics as a luminance range.
            kind: RangeKind::Luminance,
            schema: RANGE_OBJECT_SCHEMA_VERSION,
            source_hex: snapshot.source.as_hex().to_owned(),
            source_size: (sw, sh),
            rect: CoverageRect {
                x0: 0,
                y0: 0,
                x1: sw,
                y1: sh,
            },
            width,
            height,
            content_id: String::new(),
            geometry_interpretation: RANGE_GEOMETRY_VERSION,
            object_version: 1,
        };
        let samples: std::sync::Arc<[f32]> = samples.into();
        let coverage =
            lumicraft_core::build_range_coverage(&reference, width, height, samples.clone())
                .map_err(|_| ServiceError::Fault("mask.coverage"))?;
        coverage.content_id().clone_into(&mut reference.content_id);
        let result = RangeConfirmWire {
            object_id: reference.object_id.clone(),
            develop_prefix: snapshot.develop_key(),
            content_id: reference.content_id.clone(),
        };
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        archive.put_range_object(&StoredRangeObject { reference, samples })?;
        Ok(result)
    }

    /// 生成命名蒙版的最终覆盖权重预览（PNG，灰度=权重，alpha=255）。
    ///
    /// `mode`："gray" 权重→灰度；"color" 用青色叠加表示权重（画布上再与原片混合）。
    /// 无会话、无有效蒙版或档库坏对象时返回错误（fail closed，不画误导性覆盖）。
    ///
    /// # Errors
    /// 无会话、无档库、范围附件损坏或 PNG 写失败。
    pub fn mask_overlay(
        &self,
        mode: &str,
        mask_index: Option<usize>,
    ) -> Result<MaskOverlay, ServiceError> {
        let (source_size, snapshot) = {
            let state = crate::batch_export::lock(&self.state)?;
            let session = state.session.as_ref().ok_or(ServiceError::NoSession)?;
            let doc = state
                .ledger
                .as_ref()
                .and_then(|l| l.draft())
                .or_else(|| {
                    state
                        .ledger
                        .as_ref()
                        .map(crate::gesture::EditLedger::confirmed)
                })
                .cloned()
                .ok_or(ServiceError::NoSession)?;
            let revision = state
                .ledger
                .as_ref()
                .ok_or(ServiceError::NoSession)?
                .revision();
            (
                session.source.effective_size,
                lumicraft_io::snapshot_with_document(&session.source, &doc, revision),
            )
        };
        let segment = snapshot.manual_masks.as_ref();
        let no_segment = segment.is_none_or(|s| s.masks.is_empty());
        if no_segment {
            // 无蒙版：返回一张全透明的小图，前端据此清空覆盖，不报错。
            return Ok(transparent_overlay());
        }
        let ranges =
            crate::manual_mask_range::resolve_range_bindings(self, &snapshot, source_size)?;
        let compiled = CompiledMasks::compile(segment, &ranges);

        Ok(coverage_overlay(
            source_size,
            mode,
            |x, y| match mask_index {
                Some(i) => compiled.weight_at(i, x, y),
                None => compiled.final_weight_at(x, y),
            },
        ))
    }
}

pub(crate) fn coverage_overlay(
    (sw, sh): (u32, u32),
    mode: &str,
    weight: impl Fn(f32, f32) -> f32,
) -> MaskOverlay {
    let scale = (MAX_GRID as f32 / sw.max(sh) as f32).min(1.0);
    let width = ((sw as f32 * scale).round() as u32).max(1);
    let height = ((sh as f32 * scale).round() as u32).max(1);
    let mut rgba = Vec::with_capacity((width * height) as usize * 4);
    for gy in 0..height {
        for gx in 0..width {
            let x = (gx as f32 + 0.5) / width as f32 * sw as f32;
            let y = (gy as f32 + 0.5) / height as f32 * sh as f32;
            let v = (weight(x, y).clamp(0.0, 1.0) * 255.0).round() as u8;
            let px = match mode {
                "color" => [0, 190, 230, v],
                _ => [v, v, v, 255],
            };
            rgba.extend_from_slice(&px);
        }
    }
    MaskOverlay {
        rgba,
        width,
        height,
    }
}

fn cover_dimensions(sw: u32, sh: u32) -> (u32, u32) {
    let scale = (1024.0 / sw.max(sh) as f32).min(1.0);
    (
        (sw as f32 * scale).round().max(1.0) as u32,
        (sh as f32 * scale).round().max(1.0) as u32,
    )
}

fn cover_samples(
    sw: u32,
    sh: u32,
    width: u32,
    height: u32,
    weight: impl Fn(f32, f32) -> f32,
) -> Vec<f32> {
    let mut samples = Vec::with_capacity((width * height) as usize);
    for y in 0..height {
        for x in 0..width {
            samples.push(weight(
                (x as f32 + 0.5) * sw as f32 / width as f32,
                (y as f32 + 0.5) * sh as f32 / height as f32,
            ));
        }
    }
    samples
}

pub(crate) fn transparent_overlay() -> MaskOverlay {
    MaskOverlay {
        rgba: Vec::new(),
        width: 0,
        height: 0,
    }
}
