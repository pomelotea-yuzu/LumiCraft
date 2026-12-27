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
    CompiledMasks, CoverageRect, DeformField, Extent, FrameGeometry, Point, RANGE_GEOMETRY_VERSION,
    RANGE_OBJECT_SCHEMA_VERSION, RangeKind, RangeObjectRef,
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

/// V4-16：覆盖视图请求——与呈现帧的可见网格（O 或裁剪工具 G）对齐。
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MaskOverlayViewSpec {
    /// 前端呈现帧身份（激活｜修订｜取景｜编辑代次｜区域），回显供过期网格拒贴。
    pub view_key: String,
    pub activation: u64,
    pub revision: u64,
    /// 可见网格中本次呈现区域（成片 O 或裁剪工具 G 坐标）。
    pub grid_width: u32,
    pub grid_height: u32,
    pub origin_x: u32,
    pub origin_y: u32,
    /// 裁剪工具视图（可见网格为 G）；否则为成片 O。
    pub crop_view: bool,
    #[serde(default)]
    pub max_side: Option<u32>,
    /// "color" | "gray"
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default)]
    pub mask_id: Option<u32>,
    #[serde(default)]
    pub component_id: Option<u32>,
}

/// V4-16：对齐呈现帧的覆盖视图回执。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MaskOverlayView {
    pub view_key: String,
    pub request_id: String,
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub origin_x: u32,
    pub origin_y: u32,
    pub region_width: u32,
    pub region_height: u32,
    pub crop_view: bool,
}

/// 逐点把可见网格反投到源坐标求权重；留白与源外区域透明。
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "可见网格与源尺寸受上限约束，格点与权重钳制后转 u8 安全"
)]
pub(crate) fn render_view_overlay(
    geometry: &FrameGeometry,
    deform: Option<&DeformField<'_>>,
    source_size: (u32, u32),
    spec: &MaskOverlayViewSpec,
    gray: bool,
    weight_at: impl Fn(f32, f32) -> f32,
) -> Result<(Vec<u8>, u32, u32), ServiceError> {
    let visible = if spec.crop_view {
        geometry.grid()
    } else {
        geometry.output()
    };
    let right = spec.origin_x.checked_add(spec.grid_width);
    let bottom = spec.origin_y.checked_add(spec.grid_height);
    if spec.grid_width == 0
        || spec.grid_height == 0
        || right.is_none_or(|x| x > visible.width)
        || bottom.is_none_or(|y| y > visible.height)
    {
        return Err(ServiceError::Stale("mask.view_geometry"));
    }
    let max_side = spec.max_side.unwrap_or(512).clamp(16, 1024);
    let scale = (f64::from(max_side) / f64::from(spec.grid_width.max(spec.grid_height))).min(1.0);
    let gw = ((f64::from(spec.grid_width) * scale).round() as u32).max(1);
    let gh = ((f64::from(spec.grid_height) * scale).round() as u32).max(1);
    let (sw, sh) = (f64::from(source_size.0), f64::from(source_size.1));
    let mut rgba = Vec::with_capacity((gw * gh) as usize * 4);
    for gy in 0..gh {
        for gx in 0..gw {
            let vx = f64::from(spec.origin_x)
                + (f64::from(gx) + 0.5) * f64::from(spec.grid_width) / f64::from(gw);
            let vy = f64::from(spec.origin_y)
                + (f64::from(gy) + 0.5) * f64::from(spec.grid_height) / f64::from(gh);
            let displayed = if spec.crop_view {
                geometry.grid_to_source(Point::new(vx, vy))
            } else {
                geometry.output_point_to_source(Point::new(vx, vy))
            };
            let q = if let Some(field) = deform {
                if let Ok(q) = field.try_inverse(displayed) {
                    q
                } else {
                    rgba.extend_from_slice(&[0, 0, 0, 0]);
                    continue;
                }
            } else {
                displayed
            };
            if !(q.x >= 0.0 && q.y >= 0.0 && q.x < sw && q.y < sh) {
                rgba.extend_from_slice(&[0, 0, 0, 0]);
                continue;
            }
            let value = weight_at(q.x as f32, q.y as f32).clamp(0.0, 1.0);
            let code = (value * 255.0).round() as u8;
            if gray {
                rgba.extend_from_slice(&[code, code, code, 255]);
            } else {
                rgba.extend_from_slice(&[0, 190, 230, code]);
            }
        }
    }
    Ok((rgba, gw, gh))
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

    pub(crate) fn store_frozen_cover(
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

    /// V4-16：按呈现帧的可见网格与几何／形变逆映射生成蒙版覆盖视图。
    ///
    /// # Errors
    /// 无会话、激活／修订不符、几何或形变不可用、目标蒙版不存在或预算不足。
    #[allow(
        clippy::too_many_lines,
        reason = "覆盖视图需在同一处核对帧身份、解析范围与形变并求值"
    )]
    pub fn mask_overlay_view(
        &self,
        spec: &MaskOverlayViewSpec,
    ) -> Result<MaskOverlayView, ServiceError> {
        let (source_size, snapshot, doc) = {
            let state = crate::batch_export::lock(&self.state)?;
            let session = state.session.as_ref().ok_or(ServiceError::NoSession)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if state.activation_id != spec.activation || ledger.revision() != spec.revision {
                return Err(ServiceError::Stale("mask.view_revision"));
            }
            let doc = ledger.draft().unwrap_or_else(|| ledger.confirmed()).clone();
            let snapshot =
                lumicraft_io::snapshot_with_document(&session.source, &doc, ledger.revision());
            (session.source.effective_size, snapshot, doc)
        };
        let (sw, sh) = source_size;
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
        let deform = DeformField::with_ranges(
            warp.as_ref().map(|a| &a.binding),
            doc.refine.as_ref(),
            &ranges,
        )
        .map_err(|_| ServiceError::Fault("mask.deform"))?;
        let compiled = CompiledMasks::compile(snapshot.manual_masks.as_ref(), &ranges);
        let mask_index = match spec.mask_id {
            Some(mask_id) => Some(
                compiled
                    .iter()
                    .position(|mask| mask.id() == mask_id)
                    .ok_or(ServiceError::Fault("mask.target_missing"))?,
            ),
            None => None,
        };
        let max_side = spec.max_side.unwrap_or(512).clamp(16, 1024);
        let _lease = self.budget.try_acquire(
            crate::budget::BudgetKind::External,
            u64::from(max_side) * u64::from(max_side) * 4 + 128 * 1024,
        )?;
        let gray = spec.mode.as_deref() == Some("gray");
        let component_id = spec.component_id;
        let (rgba, width, height) = render_view_overlay(
            &geometry,
            deform.is_effective().then_some(&deform),
            (sw, sh),
            spec,
            gray,
            |x, y| match (mask_index, component_id) {
                (Some(index), Some(cid)) => compiled.component_weight_at(index, cid, x, y),
                (Some(index), None) => compiled.weight_at(index, x, y),
                (None, _) => compiled.final_weight_at(x, y),
            },
        )?;
        {
            let state = crate::batch_export::lock(&self.state)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if state.activation_id != spec.activation || ledger.revision() != spec.revision {
                return Err(ServiceError::Stale("mask.view_revision"));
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

    /// V4-16：把当前范围候选按呈现帧可见网格渲染成对齐覆盖（彩色）。
    ///
    /// # Errors
    /// 无候选／请求代次不符、帧身份过期、几何或形变不可用或预算不足。
    pub fn range_candidate_view_overlay(
        &self,
        request_id: &str,
        spec: &MaskOverlayViewSpec,
    ) -> Result<MaskOverlayView, ServiceError> {
        let candidate = crate::batch_export::lock(&self.range_slot)?
            .as_ref()
            .filter(|candidate| candidate.request_id == request_id)
            .cloned()
            .ok_or(ServiceError::Stale("range.candidate"))?;
        let (source_size, snapshot, doc) = {
            let state = crate::batch_export::lock(&self.state)?;
            let session = state.session.as_ref().ok_or(ServiceError::NoSession)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if state.activation_id != spec.activation
                || state.activation_id != candidate.activation
                || ledger.revision() != spec.revision
                || ledger.revision() != candidate.revision
            {
                return Err(ServiceError::Stale("range.view_revision"));
            }
            let doc = ledger.confirmed().clone();
            let snapshot =
                lumicraft_io::snapshot_with_document(&session.source, &doc, ledger.revision());
            (session.source.effective_size, snapshot, doc)
        };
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
        let deform = DeformField::with_ranges(
            warp.as_ref().map(|a| &a.binding),
            doc.refine.as_ref(),
            &ranges,
        )
        .map_err(|_| ServiceError::Fault("mask.deform"))?;
        let max_side = spec.max_side.unwrap_or(512).clamp(16, 1024);
        let _lease = self.budget.try_acquire(
            crate::budget::BudgetKind::External,
            u64::from(max_side) * u64::from(max_side) * 4 + 128 * 1024,
        )?;
        let coverage = &candidate.coverage;
        let (rgba, width, height) = render_view_overlay(
            &geometry,
            deform.is_effective().then_some(&deform),
            source_size,
            spec,
            false,
            |x, y| coverage.weight_at(x, y),
        )?;
        // 迟到回包不发布：计算期间取消/替换候选或修订变化一律作废。
        {
            let state = crate::batch_export::lock(&self.state)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if state.activation_id != spec.activation || ledger.revision() != spec.revision {
                return Err(ServiceError::Stale("range.view_revision"));
            }
            let slot = crate::batch_export::lock(&self.range_slot)?;
            if slot
                .as_ref()
                .is_none_or(|current| current.request_id != candidate.request_id)
            {
                return Err(ServiceError::Stale("range.candidate"));
            }
        }
        Ok(MaskOverlayView {
            view_key: spec.view_key.clone(),
            request_id: candidate.request_id,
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

pub(crate) fn cover_dimensions(sw: u32, sh: u32) -> (u32, u32) {
    let scale = (1024.0 / sw.max(sh) as f32).min(1.0);
    (
        (sw as f32 * scale).round().max(1.0) as u32,
        (sh as f32 * scale).round().max(1.0) as u32,
    )
}

pub(crate) fn cover_samples(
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

/// 从文档的构图／裁框／扩展段编译帧几何（形状与成像共用同一口径）。
pub(crate) fn frame_geometry_of(
    doc: &lumicraft_core::EditDocument,
    source_size: (u32, u32),
) -> Result<FrameGeometry, ServiceError> {
    let extent = Extent::new(source_size.0, source_size.1);
    let geometry = if doc.crop.is_some() {
        FrameGeometry::new_extras(extent, doc.framing, doc.crop, doc.frame_extras.clone())
    } else {
        FrameGeometry::grid_of_extras(extent, doc.framing, doc.frame_extras.clone())
    };
    geometry.map_err(|_| ServiceError::Fault("mask.view_geometry"))
}
