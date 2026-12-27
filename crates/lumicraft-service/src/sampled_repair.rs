//! V4-16 · 取样修复的服务层操作：有界找源、旧双层保护迁移与旧圆点原位转换。
//!
//! 找源与保护权重都在与成像同一份「修复前线性工作图」上求值；固定来源的确认锚点
//! 随修复项保存，重开与出片复用同一位置。

#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "源尺寸与坐标在有限工作网格内，转换后参与有限范围校验"
)]

use lumicraft_core::{
    ComponentGeometry, CoverageRefine, GradientEnd, RangeBinding, RepairEntry, RepairKind,
    RepairShape, SAMPLED_REPAIR_OPERATOR_VERSION, SampledRepair, SampledRepairSegment, SourceMode,
    repair_protection_weight, search_sampled_source,
};
use serde::{Deserialize, Serialize};

use crate::EditorService;
use crate::error::ServiceError;

/// 修复找源用的显影底图、源指纹与尺寸。
type RepairWorkingBase = (
    std::sync::Arc<crate::cache::CachedImage>,
    String,
    (u32, u32),
);

/// 找源请求：所选或待处理修复项（含目标形状与引用）与确认基线。
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RepairSourceRequest {
    pub item: SampledRepair,
    pub activation: u64,
    pub revision: u64,
    #[serde(default)]
    pub request_id: String,
}

/// 找源回执：确定的来源锚点、部分无效提示与是否与当前一致。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RepairSourceSuggestion {
    pub request_id: String,
    pub activation: u64,
    pub revision: u64,
    pub source_anchor: [f32; 2],
    pub partial: bool,
    pub valid_ratio: f32,
    pub same_as_current: bool,
}

/// 旧双层保护迁移请求。
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RepairProtectionBakeRequest {
    pub item: SampledRepair,
    pub activation: u64,
    pub revision: u64,
}

/// 旧圆点原位换源请求。
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LegacyRepairConvertRequest {
    pub spot_id: u32,
    pub source_anchor: [f32; 2],
    pub activation: u64,
    pub revision: u64,
}

/// 旧圆点原位换源回执。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LegacyRepairConvertWire {
    pub revision: u64,
    pub repair_id: u32,
}

impl EditorService {
    /// V4-16/10：以所选修复的实际目标足迹在同一份修复前工作图上找源。
    ///
    /// # Errors
    /// 激活／基线不符、冻结或草稿在途、范围依赖缺失或没有可用来源。
    pub fn find_repair_source(
        &self,
        req: &RepairSourceRequest,
    ) -> Result<RepairSourceSuggestion, ServiceError> {
        let (image, source_hex, source_size) =
            self.repair_working_base(req.activation, req.revision)?;
        let bindings = repair_bindings(self, &source_hex, source_size, &req.item)?;
        let suggestion = search_sampled_source(&image.image, &req.item, &bindings)
            .ok_or(ServiceError::Fault("repair.no_source"))?;
        // 计算期间不得切换上下文或推进修订。
        {
            let state = crate::batch_export::lock(&self.state)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if state.activation_id != req.activation
                || ledger.revision() != req.revision
                || ledger.is_frozen()
            {
                return Err(ServiceError::Stale("repair.source_context"));
            }
        }
        let dx = suggestion.anchor.x - req.item.source_anchor.x;
        let dy = suggestion.anchor.y - req.item.source_anchor.y;
        Ok(RepairSourceSuggestion {
            request_id: req.request_id.clone(),
            activation: req.activation,
            revision: req.revision,
            source_anchor: [suggestion.anchor.x, suggestion.anchor.y],
            partial: suggestion.partial,
            valid_ratio: suggestion.valid_ratio,
            same_as_current: (dx * dx + dy * dy).sqrt() < 0.5,
        })
    }

    /// V4-16/11：把旧双层保护的合成有效权重冻结成底覆盖，供迁入新解释。
    ///
    /// # Errors
    /// 激活／基线不符、冻结或草稿在途、范围依赖缺失、旧保护为空或预算不足。
    pub fn bake_repair_protection(
        &self,
        req: &RepairProtectionBakeRequest,
    ) -> Result<crate::manual_mask_range::RangeConfirmWire, ServiceError> {
        let (source_size, snapshot, source_hex) = {
            let state = crate::batch_export::lock(&self.state)?;
            let session = state.session.as_ref().ok_or(ServiceError::NoSession)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if state.activation_id != req.activation
                || ledger.revision() != req.revision
                || ledger.is_frozen()
                || ledger.gesture_owned()
                || ledger.has_draft()
            {
                return Err(ServiceError::Stale("repair.protect_context"));
            }
            let snapshot = lumicraft_io::snapshot_with_document(
                &session.source,
                ledger.confirmed(),
                ledger.revision(),
            );
            (
                session.source.effective_size,
                snapshot,
                session.source.identity.as_hex().clone(),
            )
        };
        let bindings = repair_bindings(self, &source_hex, source_size, &req.item)?;
        let (sw, sh) = source_size;
        let (width, height) = crate::mask_overlay::cover_dimensions(sw, sh);
        let _lease = self.budget.try_acquire(
            crate::budget::BudgetKind::External,
            u64::from(width) * u64::from(height) * 4,
        )?;
        let samples = crate::mask_overlay::cover_samples(sw, sh, width, height, |x, y| {
            repair_protection_weight(&req.item, &bindings, x, y)
        });
        if samples.iter().all(|&v| v == 0.0) {
            return Err(ServiceError::Fault("repair.protection_empty"));
        }
        self.store_frozen_cover(
            "repair-protect-",
            &snapshot,
            source_size,
            (width, height),
            samples,
        )
    }

    /// V4-16/12：旧圆点主动换源——按 ID 原位转换为取样修复项并一步确认。
    ///
    /// 旧数组形态在同一确认里迁入取样修复段并清空旧数组，其余圆点按原顺序保留为
    /// 兼容项；段内兼容圆点直接原位替换，不会重复追加。
    ///
    /// # Errors
    /// 激活／基线不符、冻结或草稿在途、源点越界、找不到旧圆点或提交被拒。
    pub fn convert_legacy_repair_source(
        &self,
        req: &LegacyRepairConvertRequest,
    ) -> Result<LegacyRepairConvertWire, ServiceError> {
        let [sx, sy] = req.source_anchor;
        if !sx.is_finite() || !sy.is_finite() {
            return Err(ServiceError::Fault("repair.source_outside"));
        }
        let segment = {
            let state = crate::batch_export::lock(&self.state)?;
            let session = state.session.as_ref().ok_or(ServiceError::NoSession)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if state.activation_id != req.activation
                || ledger.revision() != req.revision
                || ledger.is_frozen()
                || ledger.gesture_owned()
                || ledger.has_draft()
            {
                return Err(ServiceError::Stale("repair.legacy_context"));
            }
            let (sw, sh) = session.source.effective_size;
            if sx < 0.0 || sy < 0.0 || sx >= sw as f32 || sy >= sh as f32 {
                return Err(ServiceError::Fault("repair.source_outside"));
            }
            let document = ledger.confirmed();
            let source = GradientEnd { x: sx, y: sy };
            let mut found = false;
            let items: Vec<RepairEntry> = if let Some(existing) = document.sampled_repairs.as_ref()
                && existing.items.iter().any(
                    |entry| matches!(entry, RepairEntry::Legacy(spot) if spot.id == req.spot_id),
                ) {
                existing
                    .items
                    .iter()
                    .map(|entry| match entry {
                        RepairEntry::Legacy(spot) if spot.id == req.spot_id => {
                            found = true;
                            RepairEntry::Sampled(converted_spot_item(spot, source))
                        }
                        other => other.clone(),
                    })
                    .collect()
            } else if document
                .repair_spots
                .iter()
                .any(|spot| spot.id == req.spot_id)
            {
                found = true;
                let mut items: Vec<RepairEntry> = document
                    .repair_spots
                    .iter()
                    .map(|candidate| {
                        if candidate.id == req.spot_id {
                            RepairEntry::Sampled(converted_spot_item(candidate, source))
                        } else {
                            RepairEntry::Legacy(*candidate)
                        }
                    })
                    .collect();
                if let Some(existing) = document.sampled_repairs.as_ref() {
                    items.extend(existing.items.iter().cloned());
                }
                items
            } else {
                Vec::new()
            };
            if !found {
                return Err(ServiceError::Fault("repair.legacy_missing"));
            }
            SampledRepairSegment {
                version: lumicraft_core::SAMPLED_REPAIR_SEGMENT_VERSION,
                items,
            }
        };
        self.set_sampled_repairs(Some(segment))?;
        let snapshot = self.commit()?;
        Ok(LegacyRepairConvertWire {
            revision: snapshot.revision,
            repair_id: req.spot_id,
        })
    }

    /// 取样修复找源/迁移共用的修复前工作图（与成像同一份显影底图，排除下游效果）。
    fn repair_working_base(
        &self,
        activation: u64,
        revision: u64,
    ) -> Result<RepairWorkingBase, ServiceError> {
        let (source, bytes, snapshot) = {
            let state = crate::batch_export::lock(&self.state)?;
            let session = state.session.as_ref().ok_or(ServiceError::NoSession)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if state.activation_id != activation
                || ledger.revision() != revision
                || ledger.is_frozen()
                || ledger.gesture_owned()
                || ledger.has_draft()
            {
                return Err(ServiceError::Stale("repair.source_context"));
            }
            let snapshot = lumicraft_io::snapshot_with_document(
                &session.source,
                ledger.confirmed(),
                ledger.revision(),
            );
            (session.source().clone(), session.verified()?, snapshot)
        };
        let upstream = snapshot.upstream_only();
        upstream.validate_params()?;
        let plan =
            lumicraft_core::RenderPlan::compile(&upstream, lumicraft_core::RenderTarget::Full)?;
        let image = self.working_for(&source, &bytes, &plan)?;
        let size = (image.image.width(), image.image.height());
        Ok((image, upstream.source.as_hex().to_string(), size))
    }
}

fn converted_spot_item(spot: &lumicraft_core::RepairSpot, source: GradientEnd) -> SampledRepair {
    SampledRepair {
        id: spot.id,
        kind: RepairKind::Point,
        enabled: true,
        strength: 1.0,
        algorithm_version: SAMPLED_REPAIR_OPERATOR_VERSION,
        target: RepairShape::Circle {
            center: spot.center,
            radius: spot.radius as f32,
            // 旧圆点羽化起点 0.6r → 相对羽化 0.4。
            feather: 0.4,
        },
        target_refine: CoverageRefine::default(),
        protection: None,
        boundary: None,
        protection_cover: None,
        donor_cover: None,
        target_anchor: spot.center,
        source_anchor: source,
        source_mode: SourceMode::Manual,
        range_refs: Vec::new(),
    }
}

/// 汇总修复项引用到的固定范围对象并按同一口径校验加载。
fn repair_bindings(
    service: &EditorService,
    source_hex: &str,
    source_size: (u32, u32),
    item: &SampledRepair,
) -> Result<Vec<RangeBinding>, ServiceError> {
    let mut ids: Vec<String> = item.range_refs.clone();
    for cover in [&item.boundary, &item.protection_cover, &item.donor_cover]
        .into_iter()
        .flatten()
    {
        ids.push(cover.object_id.clone());
    }
    collect_shape_refs(&item.target, &mut ids);
    if let Some(protection) = &item.protection {
        collect_shape_refs(&protection.shape, &mut ids);
    }
    ids.sort();
    ids.dedup();
    let archive = service
        .archive_handle()
        .ok_or(ServiceError::Fault("archive.detached"))?;
    let mut bindings = Vec::new();
    for object_id in ids {
        let stored = archive
            .load_range_object(&object_id)?
            .ok_or(ServiceError::Fault("repair.range_missing"))?;
        if stored.reference.source_hex != source_hex || stored.reference.source_size != source_size
        {
            return Err(ServiceError::Fault("repair.range_binding"));
        }
        let binding = stored
            .binding()
            .map_err(|_| ServiceError::Fault("repair.range_mismatch"))?;
        bindings.push(lumicraft_core::range_binding(&binding));
    }
    Ok(bindings)
}

fn collect_shape_refs(shape: &RepairShape, out: &mut Vec<String>) {
    if let RepairShape::Area { components, .. } = shape {
        for component in components {
            match &component.geometry {
                ComponentGeometry::ColorRange { object_id, .. }
                | ComponentGeometry::LuminanceRange { object_id, .. }
                | ComponentGeometry::Automatic { object_id, .. } => out.push(object_id.clone()),
                _ => {}
            }
        }
    }
}
