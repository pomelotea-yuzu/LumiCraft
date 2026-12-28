//! FIX10 · 图层调整改目标与范围投影：把原范围按新目标网格重建为新的档库范围对象。
//!
//! 投影只读取已确认文档并按目标网格重采样覆盖；对象写入不可变范围表，文档仍由调用方
//! 通过既有确认事务一次提交，因而改目标与范围替换只产生一个可撤销步。数据缺件或网格
//! 不匹配时 fail closed，不静默把旧网格蒙版套到新目标。

#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::too_many_lines,
    reason = "投影在受限尺寸内做像素中心双线性采样，展开目标网格映射更清晰"
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use lumicraft_core::{
    AutoSelectKind, CoverageRect, EditDocument, Extent, FrameGeometry, LayerComposition, LayerKind,
    LayerNode, Point, RANGE_GEOMETRY_VERSION, RANGE_OBJECT_SCHEMA_VERSION, ROOT_NODE_ID, RangeKind,
    RangeObjectRef,
};
use serde::{Deserialize, Serialize};

use crate::EditorService;
use crate::archive::{Archive, StoredRangeObject};
use crate::confirm::ConfirmContext;
use crate::error::ServiceError;
use crate::layer_tree::{self, MaskGridKind, MaskTarget};

static PROJECTION_SEQ: AtomicU64 = AtomicU64::new(1);

/// 带蒙版调整改目标前，为新目标网格投影原范围的请求。
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectAdjustmentMaskReq {
    #[serde(flatten)]
    pub confirm: ConfirmContext,
    pub adjustment_id: u64,
    pub target_id: u64,
}

/// 复制命名蒙版范围到图层节点（内容层或调整行）的请求。
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CopyManualMaskReq {
    #[serde(flatten)]
    pub confirm: ConfirmContext,
    pub node_id: u64,
    #[serde(default)]
    pub manual_mask_id: Option<u32>,
}

/// 新建范围对象引用；调用方把返回的引用写进树蒙版并随整树一次确认。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectedLayerMask {
    pub object_id: String,
    pub content_id: String,
}

struct ProjectionBase {
    tree: LayerComposition,
    document: EditDocument,
    snapshot: lumicraft_core::ImagingSnapshot,
    source_hex: String,
    source_size: (u32, u32),
    geometry: FrameGeometry,
    output: (u32, u32),
    archive: Arc<Archive>,
}

impl EditorService {
    fn projection_base(&self, confirm: &ConfirmContext) -> Result<ProjectionBase, ServiceError> {
        let (tree, document, snapshot, source_hex, source_size, geometry, output) = {
            let state = crate::lock(&self.state)?;
            self.validate_confirm_locked(&state, confirm)?;
            let session = state.session.as_ref().ok_or(ServiceError::NoSession)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if ledger.gesture_owned() || ledger.has_draft() {
                return Err(ServiceError::Busy("confirm.draft"));
            }
            let document = ledger.confirmed().clone();
            let snapshot =
                lumicraft_io::snapshot_with_document(&session.source, &document, ledger.revision());
            snapshot.validate_params()?;
            let tree = snapshot
                .layer_composition
                .clone()
                .filter(LayerComposition::is_effective)
                .ok_or(ServiceError::Fault("layer_tree.no_tree"))?;
            let source_hex = snapshot.source.as_hex().to_string();
            let source_size = session.source.effective_size;
            let geometry = snapshot.geometry(Extent::new(source_size.0, source_size.1))?;
            let output = geometry.output();
            (
                tree,
                document,
                snapshot,
                source_hex,
                source_size,
                geometry,
                (output.width.max(1), output.height.max(1)),
            )
        };
        let archive = self.archive_handle().ok_or(ServiceError::NoSession)?;
        Ok(ProjectionBase {
            tree,
            document,
            snapshot,
            source_hex,
            source_size,
            geometry,
            output,
            archive,
        })
    }

    /// 为带蒙版调整改到新目标投影原范围；只写新的不可变范围对象，不改确认文档。
    ///
    /// # Errors
    ///
    /// 激活/修订等身份过期、树或节点不存在、调整无可用蒙版、目标非法或覆盖解析失败。
    pub fn project_adjustment_mask(
        &self,
        req: &ProjectAdjustmentMaskReq,
    ) -> Result<ProjectedLayerMask, ServiceError> {
        let base = self.projection_base(&req.confirm)?;
        let (old_owner, adjustment) = find_with_parent(&base.tree.root, req.adjustment_id, None)
            .ok_or(ServiceError::Fault("layer_adjust.mask_missing"))?;
        if !matches!(adjustment.kind, LayerKind::Adjustment(_)) {
            return Err(ServiceError::Fault("layer_adjust.not_adjustment"));
        }
        if adjustment
            .mask
            .as_ref()
            .is_none_or(|mask| mask.object_id.is_empty() || mask.content_id.is_empty())
        {
            return Err(ServiceError::Fault("layer_adjust.mask_missing"));
        }
        let old_parent_id = old_owner.map_or(ROOT_NODE_ID, |owner| owner.id);
        if req.target_id == old_parent_id {
            return Err(ServiceError::Fault("layer_adjust.same_target"));
        }
        if req.target_id == adjustment.id {
            return Err(ServiceError::Fault("layer_adjust.target_invalid"));
        }
        // 停用蒙版不进入求值；投影仍按原覆盖内容执行，便于换目标后重新启用。
        let mut probe = adjustment.clone();
        if let Some(probe_mask) = probe.mask.as_mut() {
            probe_mask.enabled = true;
        }
        let old_output = layer_tree::resolve_node_mask_coverage(
            &probe,
            old_owner,
            Some(&base.archive),
            &base.source_hex,
            base.source_size,
            &base.geometry,
            base.output.0,
            base.output.1,
        )
        .map_err(layer_tree::LayerMaskError::into_service)?
        .ok_or(ServiceError::Fault("layer_adjust.mask_missing"))?;
        let new_owner = if req.target_id == ROOT_NODE_ID {
            None
        } else {
            let (_, target) = find_with_parent(&base.tree.root, req.target_id, None)
                .ok_or(ServiceError::Fault("layer_adjust.target_missing"))?;
            if !target.kind.is_content() {
                return Err(ServiceError::Fault("layer_adjust.target_invalid"));
            }
            Some(target)
        };
        let target = layer_tree::effect_mask_target(
            new_owner,
            &base.source_hex,
            base.source_size,
            &base.geometry,
            base.output.0,
            base.output.1,
        );
        let (width, height) = crate::mask_overlay::cover_dimensions(target.width, target.height);
        let samples = project_output_coverage(&old_output, base.output, &target, width, height)?;
        store_projected_mask(&base.archive, &target, width, height, samples)
    }

    /// 把命名蒙版（或指定 ID 的命名蒙版）按所选图层节点的目标网格投影为范围对象。
    ///
    /// # Errors
    ///
    /// 身份过期、无图层树/节点、无可用命名蒙版、范围依赖缺失或对象写入失败。
    pub fn copy_manual_mask_to_layer(
        &self,
        req: &CopyManualMaskReq,
    ) -> Result<ProjectedLayerMask, ServiceError> {
        let base = self.projection_base(&req.confirm)?;
        let (owner, node) = find_with_parent(&base.tree.root, req.node_id, None)
            .ok_or(ServiceError::Fault("layer_adjust.node_missing"))?;
        let target = if node.kind.is_effect() {
            layer_tree::effect_mask_target(
                owner,
                &base.source_hex,
                base.source_size,
                &base.geometry,
                base.output.0,
                base.output.1,
            )
        } else if node.kind.is_content() {
            layer_tree::node_mask_target(
                node,
                &base.source_hex,
                base.source_size,
                &base.geometry,
                base.output.0,
                base.output.1,
            )
        } else {
            return Err(ServiceError::Fault("layer_adjust.target_invalid"));
        };
        let segment = base
            .document
            .manual_masks
            .as_ref()
            .ok_or(ServiceError::Fault("layer_mask.manual_missing"))?;
        let selected = match req.manual_mask_id {
            Some(id) => segment
                .masks
                .iter()
                .position(|mask| mask.id == id && mask.is_effective())
                .ok_or(ServiceError::Fault("layer_mask.manual_missing"))?,
            None => segment
                .masks
                .iter()
                .position(lumicraft_core::ManualMask::is_effective)
                .ok_or(ServiceError::Fault("layer_mask.manual_missing"))?,
        };
        let ranges = crate::manual_mask_range::resolve_range_bindings(
            self,
            &base.snapshot,
            base.source_size,
        )?;
        let compiled = lumicraft_core::CompiledMasks::compile(Some(segment), &ranges);
        let (width, height) = crate::mask_overlay::cover_dimensions(target.width, target.height);
        let samples = project_manual_coverage(
            &compiled,
            selected,
            &target,
            &base.geometry,
            base.output,
            base.source_size,
            width,
            height,
        )?;
        store_projected_mask(&base.archive, &target, width, height, samples)
    }
}

fn find_with_parent<'a>(
    node: &'a LayerNode,
    id: u64,
    parent: Option<&'a LayerNode>,
) -> Option<(Option<&'a LayerNode>, &'a LayerNode)> {
    if node.id == id {
        let owner = parent.filter(|parent| parent.id != ROOT_NODE_ID);
        return Some((owner, node));
    }
    node.children
        .iter()
        .find_map(|child| find_with_parent(child, id, Some(node)))
}

fn target_grid_to_output(
    cx: f64,
    cy: f64,
    target: &MaskTarget,
    output: (u32, u32),
) -> Result<(f64, f64), ServiceError> {
    match target.kind {
        MaskGridKind::Output => Ok((cx, cy)),
        MaskGridKind::Source => {
            let geometry = target
                .geometry
                .as_ref()
                .ok_or(ServiceError::Fault("layer_adjust.target_geometry"))?;
            let grid = geometry.source_to_grid(Point::new(cx, cy));
            let point = geometry.grid_to_output(grid);
            Ok((point.x, point.y))
        }
        MaskGridKind::Asset => {
            let aw = f64::from(target.width.max(1));
            let ah = f64::from(target.height.max(1));
            let (ow, oh) = (f64::from(output.0), f64::from(output.1));
            let scale = (ow / aw).min(oh / ah);
            Ok((
                ow / 2.0 + (cx - aw / 2.0) * scale,
                oh / 2.0 + (cy - ah / 2.0) * scale,
            ))
        }
    }
}

fn project_output_coverage(
    old_output: &[f32],
    output: (u32, u32),
    target: &MaskTarget,
    width: u32,
    height: u32,
) -> Result<Vec<f32>, ServiceError> {
    let (ow, oh) = output;
    let target_w = f64::from(target.width.max(1));
    let target_h = f64::from(target.height.max(1));
    let mut samples = Vec::with_capacity((width as usize) * (height as usize));
    for y in 0..height {
        let cy = (f64::from(y) + 0.5) * target_h / f64::from(height);
        for x in 0..width {
            let cx = (f64::from(x) + 0.5) * target_w / f64::from(width);
            let (ox, oy) = target_grid_to_output(cx, cy, target, output)?;
            let value =
                layer_tree::sample_coverage(old_output, ow, oh, ox as f32 - 0.5, oy as f32 - 0.5);
            samples.push(value.clamp(0.0, 1.0));
        }
    }
    Ok(samples)
}

#[allow(
    clippy::too_many_arguments,
    reason = "命名蒙版投影需要已编译蒙版、目标网格、几何与输出尺寸"
)]
fn project_manual_coverage(
    compiled: &lumicraft_core::CompiledMasks,
    mask_index: usize,
    target: &MaskTarget,
    geometry: &FrameGeometry,
    output: (u32, u32),
    source_size: (u32, u32),
    width: u32,
    height: u32,
) -> Result<Vec<f32>, ServiceError> {
    let target_w = f64::from(target.width.max(1));
    let target_h = f64::from(target.height.max(1));
    let (sw, sh) = (f64::from(source_size.0), f64::from(source_size.1));
    let mut samples = Vec::with_capacity((width as usize) * (height as usize));
    for y in 0..height {
        let cy = (f64::from(y) + 0.5) * target_h / f64::from(height);
        for x in 0..width {
            let cx = (f64::from(x) + 0.5) * target_w / f64::from(width);
            let source = match target.kind {
                MaskGridKind::Source => Point::new(cx, cy),
                MaskGridKind::Output => geometry.output_point_to_source(Point::new(cx, cy)),
                MaskGridKind::Asset => {
                    let (ox, oy) = target_grid_to_output(cx, cy, target, output)?;
                    geometry.output_point_to_source(Point::new(ox, oy))
                }
            };
            let value = if source.x >= 0.0 && source.y >= 0.0 && source.x < sw && source.y < sh {
                compiled.weight_at(mask_index, source.x as f32, source.y as f32)
            } else {
                0.0
            };
            samples.push(value.clamp(0.0, 1.0));
        }
    }
    Ok(samples)
}

fn store_projected_mask(
    archive: &Archive,
    target: &MaskTarget,
    width: u32,
    height: u32,
    samples: Vec<f32>,
) -> Result<ProjectedLayerMask, ServiceError> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let object_id = format!(
        "layer-mask-{nanos:016x}-{}",
        PROJECTION_SEQ.fetch_add(1, Ordering::SeqCst)
    );
    let mut reference = RangeObjectRef {
        object_id: object_id.clone(),
        kind: RangeKind::Auto(AutoSelectKind::Object),
        schema: RANGE_OBJECT_SCHEMA_VERSION,
        source_hex: target.source_hex.clone(),
        source_size: (target.width, target.height),
        rect: CoverageRect {
            x0: 0,
            y0: 0,
            x1: target.width,
            y1: target.height,
        },
        width,
        height,
        content_id: String::new(),
        geometry_interpretation: RANGE_GEOMETRY_VERSION,
        object_version: 1,
    };
    let coverage = lumicraft_core::build_range_coverage(&reference, width, height, samples.into())
        .map_err(|_| ServiceError::Fault("layer_mask.project_build"))?;
    let content_id = coverage.content_id().to_string();
    reference.content_id.clone_from(&content_id);
    let stored = StoredRangeObject::new(reference, &coverage);
    archive.put_range_object(&stored)?;
    Ok(ProjectedLayerMask {
        object_id,
        content_id,
    })
}
