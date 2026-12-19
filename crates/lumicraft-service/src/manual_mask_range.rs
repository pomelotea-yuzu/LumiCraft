//! V3-11 · 固定颜色／亮度范围的服务层：从显影底图生成候选、确认入档、解析附件。
//!
//! 普通图在全局曝光前取样、RAW 用当前有效显影（设计 §3 / 审阅 R2）：本模块用
//! `upstream_only` 的显影工作图取样，与显示色域、全局创意调色、其它局部效果和 LUT 解耦。
//! 确认后的对象按源指纹／S 尺寸／几何解释／对象版本／内容校验，不含显影键。

use std::sync::Arc;

use lumicraft_core::{
    AnalysisRequestKey, ColorRangeRule, CoverageRect, LuminanceRangeRule, RangeKind,
    RangeObjectBinding, RangeObjectRef,
};
use serde::{Deserialize, Serialize};

use crate::EditorService;
use crate::analysis::canonical_request;
use crate::archive::StoredRangeObject;
use crate::error::ServiceError;

/// 范围选择规则的序列化形式；前端传规则，服务按类型求值。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RangeRuleWire {
    Color {
        sample_rgb: [f32; 3],
        hue_width: f32,
        softness: f32,
        chroma_gate: bool,
    },
    Luminance {
        low: f32,
        high: f32,
        soft_low: f32,
        soft_high: f32,
    },
}

impl RangeRuleWire {
    fn kind(&self) -> RangeKind {
        match self {
            Self::Color { .. } => RangeKind::Color,
            Self::Luminance { .. } => RangeKind::Luminance,
        }
    }

    /// 规则内容摘要串，进入候选请求键的 provider 字段以便过期候选失效。
    fn signature(&self) -> String {
        match self {
            Self::Color {
                sample_rgb,
                hue_width,
                softness,
                chroma_gate,
            } => format!(
                "color:{},{},{},{},{},{}",
                sample_rgb[0].to_bits(),
                sample_rgb[1].to_bits(),
                sample_rgb[2].to_bits(),
                hue_width.to_bits(),
                softness.to_bits(),
                u8::from(*chroma_gate)
            ),
            Self::Luminance {
                low,
                high,
                soft_low,
                soft_high,
            } => format!(
                "luma:{},{},{},{}",
                low.to_bits(),
                high.to_bits(),
                soft_low.to_bits(),
                soft_high.to_bits()
            ),
        }
    }
}

/// 生成候选的遥测回执，供右栏展示与原覆盖对照。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RangeCandidateWire {
    pub kind: RangeKind,
    /// 生成时的显影前缀（追溯用，不进已确认对象校验）。
    pub develop_prefix: String,
    pub width: u32,
    pub height: u32,
    pub rect: CoverageRect,
    /// 候选内容摘要，确认时按它核对，防止确认到另一份候选。
    pub content_id: String,
    /// 近灰样本提示：改用亮度或换取样点。
    pub near_gray_sample: bool,
}

/// 确认回执：调用方据此把范围组件挂到蒙版并走正常提交。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RangeConfirmWire {
    pub object_id: String,
    pub develop_prefix: String,
    pub content_id: String,
}

/// 生成候选后暂存在服务内的样本；确认消费后由调用方清掉槽。
#[derive(Debug, Clone)]
pub(crate) struct RangeCandidate {
    pub key: AnalysisRequestKey,
    pub wire: RangeCandidateWire,
    pub coverage: lumicraft_core::CoverageMap,
    pub activation: u64,
}

/// 范围候选覆盖预览：RGBA 网格 + 覆盖矩形（源像素），供画布对照。
#[derive(Debug, Clone)]
pub struct RangeCandidatePreview {
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub rect_x0: u32,
    pub rect_y0: u32,
    pub rect_x1: u32,
    pub rect_y1: u32,
}

impl EditorService {
    /// 读取当前范围候选的覆盖权重作预览（青色=权重）。不写编辑、不进存档。
    /// 无候选时返回空预览（width=0），前端据此清空。
    #[must_use]
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "覆盖权重已钳到 0..1，乘 255 后 cast 安全"
    )]
    pub fn range_candidate_preview(&self) -> Option<RangeCandidatePreview> {
        let slot = crate::batch_export::lock(&self.range_slot).ok()?;
        let candidate = slot.as_ref()?;
        let cov = &candidate.coverage;
        let (width, height) = (cov.width(), cov.height());
        if width == 0 || height == 0 {
            return None;
        }
        let rect = cov.rect();
        let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
        for &weight in cov.samples() {
            let w = weight.clamp(0.0, 1.0);
            let a = (w * 255.0).round() as u8;
            rgba.extend_from_slice(&[0, 200, 235, a]);
        }
        Some(RangeCandidatePreview {
            rgba,
            width,
            height,
            rect_x0: rect.x0,
            rect_y0: rect.y0,
            rect_x1: rect.x1,
            rect_y1: rect.y1,
        })
    }

    /// 从当前显影底图按规则生成范围候选；不写编辑、不进存档。
    ///
    /// # Errors
    /// 无会话、预算不足或候选代次失效。
    #[allow(
        clippy::too_many_lines,
        clippy::needless_pass_by_value,
        reason = "取样按规则展开、逐类型求值与候选封装集中一处，规则只读不消费"
    )]
    pub fn request_range_candidate(
        &self,
        rule: RangeRuleWire,
    ) -> Result<RangeCandidateWire, ServiceError> {
        let session = {
            let state = crate::batch_export::lock(&self.state)?;
            Arc::clone(state.session.as_ref().ok_or(ServiceError::NoSession)?)
        };
        let snapshot = self.snapshot_of_confirmed()?;
        let upstream = snapshot.upstream_only();
        upstream.validate_params()?;
        let mut key = canonical_request(
            upstream.source.as_hex(),
            &upstream.develop_key(),
            session.source.effective_size,
            &format!("manual-range-{}", rule.signature()),
        );
        key.result_type = rule.kind().result_type().to_string();
        let plan =
            lumicraft_core::RenderPlan::compile(&upstream, lumicraft_core::RenderTarget::Full)?;
        if plan.develop_key() != key.develop_key {
            return Err(ServiceError::Stale("range.develop"));
        }
        let bytes = session.verified()?;
        let working = self.working_for(&session.source, &bytes, &plan)?;
        let size = (working.image.width(), working.image.height());
        if size != key.source_size {
            return Err(ServiceError::Stale("range.source_size"));
        }
        let samples = match &rule {
            RangeRuleWire::Color {
                sample_rgb,
                hue_width,
                softness,
                chroma_gate,
            } => {
                let spec = ColorRangeRule {
                    sample_rgb: *sample_rgb,
                    hue_width: *hue_width,
                    softness: *softness,
                    chroma_gate: *chroma_gate,
                };
                lumicraft_core::color_coverage(&spec, &working.image)
            }
            RangeRuleWire::Luminance {
                low,
                high,
                soft_low,
                soft_high,
            } => {
                let spec = LuminanceRangeRule {
                    low: *low,
                    high: *high,
                    soft_low: *soft_low,
                    soft_high: *soft_high,
                };
                lumicraft_core::luminance_coverage(&spec, &working.image)
            }
        };
        let rect = CoverageRect {
            x0: 0,
            y0: 0,
            x1: size.0,
            y1: size.1,
        };
        let coverage = lumicraft_core::build_range_coverage(
            &RangeObjectRef {
                object_id: String::new(),
                kind: rule.kind(),
                schema: lumicraft_core::RANGE_OBJECT_SCHEMA_VERSION,
                source_hex: key.source_hex.clone(),
                source_size: size,
                rect,
                width: size.0,
                height: size.1,
                content_id: String::new(),
                geometry_interpretation: lumicraft_core::RANGE_GEOMETRY_VERSION,
                object_version: lumicraft_core::COLOR_RANGE_RULE_VERSION,
            },
            size.0,
            size.1,
            samples.into(),
        )
        .map_err(|_| ServiceError::Fault("range.coverage"))?;
        let near_gray = matches!(
            &rule,
            RangeRuleWire::Color { sample_rgb, .. }
                if ColorRangeRule {
                    sample_rgb: *sample_rgb,
                    hue_width: 30.0,
                    softness: 10.0,
                    chroma_gate: true,
                }
                .sample_near_gray()
        );
        let wire = RangeCandidateWire {
            kind: rule.kind(),
            develop_prefix: key.develop_key.clone(),
            width: size.0,
            height: size.1,
            rect,
            content_id: coverage.content_id().to_string(),
            near_gray_sample: near_gray,
        };
        let activation = {
            let state = crate::batch_export::lock(&self.state)?;
            state.activation_id
        };
        *crate::batch_export::lock(&self.range_slot)? = Some(RangeCandidate {
            key,
            wire: wire.clone(),
            coverage,
            activation,
        });
        Ok(wire)
    }

    /// 确认当前候选：把不可变覆盖对象写入档库，返回引用身份供调用方挂到蒙版组件。
    ///
    /// 返回 `(object_id, develop_prefix, content_id)`：调用方用它们构造
    /// `ComponentGeometry::ColorRange/LuminanceRange` 并经 `set_manual_masks` 提交，
    /// 或经批量同步复用。取消或候选过期均不写任何状态；对象按内容寻址，重复写失败。
    ///
    /// # Errors
    /// 无候选、候选代次失效、无会话、无档库或档库写失败。
    pub fn confirm_range_candidate(&self) -> Result<RangeConfirmWire, ServiceError> {
        use std::sync::atomic::Ordering;

        static OBJECT_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let candidate = crate::batch_export::lock(&self.range_slot)?
            .take()
            .ok_or(ServiceError::Stale("range.candidate"))?;
        let activation = {
            let state = crate::batch_export::lock(&self.state)?;
            if state.session.is_none() {
                return Err(ServiceError::NoSession);
            }
            state.activation_id
        };
        if candidate.activation != activation {
            return Err(ServiceError::Stale("range.candidate_context"));
        }
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let object_id = format!(
            "range-{nanos:016x}-{}",
            OBJECT_SEQ.fetch_add(1, Ordering::SeqCst)
        );
        let reference = RangeObjectRef {
            object_id: object_id.clone(),
            kind: candidate.wire.kind,
            schema: lumicraft_core::RANGE_OBJECT_SCHEMA_VERSION,
            source_hex: candidate.key.source_hex.clone(),
            source_size: candidate.key.source_size,
            rect: candidate.wire.rect,
            width: candidate.wire.width,
            height: candidate.wire.height,
            content_id: candidate.coverage.content_id().to_string(),
            geometry_interpretation: lumicraft_core::RANGE_GEOMETRY_VERSION,
            object_version: lumicraft_core::COLOR_RANGE_RULE_VERSION,
        };
        let stored = StoredRangeObject::new(reference, &candidate.coverage);
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        archive
            .put_range_object(&stored)
            .map_err(|_| ServiceError::Fault("range.persist"))?;
        Ok(RangeConfirmWire {
            object_id,
            develop_prefix: candidate.wire.develop_prefix,
            content_id: candidate.coverage.content_id().to_string(),
        })
    }
}

/// 从快照解析并转成执行侧范围绑定；供预览、出片接纳、重试与续跑共用，
/// 保证所有路径按同一组对象编身份（审阅 R3）。
///
/// # Errors
/// 档库不可用、对象缺失／损坏或绑定不符。
pub(crate) fn resolve_range_bindings(
    service: &EditorService,
    snapshot: &lumicraft_core::ImagingSnapshot,
    source_size: (u32, u32),
) -> Result<Vec<lumicraft_core::RangeBinding>, ServiceError> {
    let objects = resolve_range_attachments(service, snapshot, source_size)?;
    Ok(objects.iter().map(lumicraft_core::range_binding).collect())
}

/// V3-12：从一处修复形状里收集固定范围对象引用（目标或保护各自调用）。
fn collect_shape_range_refs(shape: &lumicraft_core::RepairShape, wanted: &mut Vec<String>) {
    use lumicraft_core::RepairShape;
    if let RepairShape::Area { components, .. } = shape {
        for component in components {
            if !component.enabled {
                continue;
            }
            match &component.geometry {
                lumicraft_core::ComponentGeometry::ColorRange { object_id, .. }
                | lumicraft_core::ComponentGeometry::LuminanceRange { object_id, .. }
                | lumicraft_core::ComponentGeometry::Automatic { object_id, .. } => {
                    wanted.push(object_id.clone());
                }
                _ => {}
            }
        }
    }
}

/// V3-14：从一处取样修复收集全部固定范围对象引用：借用的范围、目标/保护形状、
/// 人物边界上限与最终保护覆盖。边界/保护缺失会让求值器把整项旁路，故一并收集。
fn collect_repair_range_refs(repair: &lumicraft_core::SampledRepair, wanted: &mut Vec<String>) {
    for reference in &repair.range_refs {
        wanted.push(reference.clone());
    }
    collect_shape_range_refs(&repair.target, wanted);
    if let Some(protection) = &repair.protection {
        collect_shape_range_refs(&protection.shape, wanted);
    }
    if let Some(boundary) = &repair.boundary {
        wanted.push(boundary.object_id.clone());
    }
    if let Some(cover) = &repair.protection_cover {
        wanted.push(cover.object_id.clone());
    }
}

/// 从确切快照解析手动蒙版引用的固定范围附件；坏对象 fail closed。
///
/// # Errors
/// 档库不可用、对象缺失／损坏或源身份／尺寸／几何／版本／内容不符。
pub(crate) fn resolve_range_attachments(
    service: &EditorService,
    snapshot: &lumicraft_core::ImagingSnapshot,
    source_size: (u32, u32),
) -> Result<Vec<RangeObjectBinding>, ServiceError> {
    use lumicraft_core::ComponentGeometry;

    let mut wanted = Vec::new();
    if let Some(segment) = snapshot.manual_masks.as_ref() {
        for mask in &segment.masks {
            // FIX09 T01：停用蒙版的引用随编辑保存，但不能参与依赖解析——否则一个
            // 停用项的坏引用会让无关出片与覆盖预览整体失败（设计 §2）。重新启用时
            // 这条路径会重新收集并核对。
            if !mask.enabled {
                continue;
            }
            for component in &mask.components {
                if !component.enabled || !component.geometry.is_effective() {
                    continue;
                }
                match &component.geometry {
                    ComponentGeometry::ColorRange { object_id, .. }
                    | ComponentGeometry::LuminanceRange { object_id, .. }
                    | ComponentGeometry::Automatic { object_id, .. } => {
                        wanted.push(object_id.clone());
                    }
                    _ => {}
                }
            }
            // V3-14：人物边界上限与最终保护覆盖也是不可变范围对象，须随快照解析，
            // 否则求值器找不到绑定会把整张蒙版旁路（fail closed）。
            if let Some(boundary) = &mask.boundary {
                wanted.push(boundary.object_id.clone());
            }
            if let Some(protection) = &mask.protection {
                wanted.push(protection.object_id.clone());
            }
        }
    }
    // V3-12：取样修复的目标与保护也引用固定范围；即使「局部」里已无原蒙版，
    // 仍要按修复段内的引用收集对象，坏对象在求值器里 fail closed。
    if let Some(segment) = snapshot.sampled_repairs.as_ref() {
        for entry in &segment.items {
            if let lumicraft_core::RepairEntry::Sampled(repair) = entry {
                collect_repair_range_refs(repair, &mut wanted);
            }
        }
    }
    if wanted.is_empty() {
        return Ok(Vec::new());
    }
    let archive = service
        .archive_handle()
        .ok_or(ServiceError::Fault("archive.detached"))?;
    let mut bindings = Vec::new();
    for object_id in wanted {
        let stored = archive
            .load_range_object(&object_id)?
            .ok_or(ServiceError::Fault("range.mask_missing"))?;
        if stored.reference.source_hex != snapshot.source.as_hex()
            || stored.reference.source_size != source_size
        {
            return Err(ServiceError::Fault("range.mask_binding"));
        }
        let binding = stored
            .binding()
            .map_err(|_| ServiceError::Fault("range.mask_mismatch"))?;
        if !bindings
            .iter()
            .any(|used: &RangeObjectBinding| used.object_id() == binding.object_id())
        {
            bindings.push(binding);
        }
    }
    Ok(bindings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumicraft_core::{BlendOp, ComponentGeometry, MaskComponent, RepairShape};

    fn range_component(id: u32, object_id: &str) -> MaskComponent {
        MaskComponent {
            id,
            enabled: true,
            blend: BlendOp::Add,
            inverted: false,
            geometry: ComponentGeometry::ColorRange {
                object_id: object_id.to_string(),
                develop_prefix: "dev".to_string(),
            },
        }
    }

    #[test]
    fn v312_sampled_repair_shape_range_refs_are_collected() {
        let shape = RepairShape::Area {
            components: vec![
                range_component(1, "target-range"),
                MaskComponent {
                    id: 2,
                    enabled: false,
                    ..range_component(2, "disabled-range")
                },
            ],
            inverted: false,
        };
        let mut wanted = Vec::new();
        collect_shape_range_refs(&shape, &mut wanted);
        assert_eq!(wanted, vec!["target-range".to_string()]);
        assert!(
            !wanted.iter().any(|id| id == "disabled-range"),
            "停用组件不收集"
        );
    }

    #[test]
    fn v314_repair_boundary_and_protection_cover_refs_are_collected() {
        use lumicraft_core::{
            AutoCoverRef, GradientEnd, RepairKind, SAMPLED_REPAIR_OPERATOR_VERSION, SampledRepair,
            SourceMode,
        };
        let repair = SampledRepair {
            id: 1,
            kind: RepairKind::Point,
            enabled: true,
            strength: 1.0,
            algorithm_version: SAMPLED_REPAIR_OPERATOR_VERSION,
            target: RepairShape::Circle {
                center: GradientEnd { x: 4.0, y: 4.0 },
                radius: 3.0,
                feather: 0.0,
            },
            target_refine: lumicraft_core::CoverageRefine::default(),
            protection: None,
            boundary: Some(AutoCoverRef {
                object_id: "person-boundary".to_string(),
                develop_prefix: "dev".to_string(),
            }),
            protection_cover: Some(AutoCoverRef {
                object_id: "glass-protection".to_string(),
                develop_prefix: "dev".to_string(),
            }),
            target_anchor: GradientEnd { x: 4.0, y: 4.0 },
            source_anchor: GradientEnd { x: 9.0, y: 4.0 },
            source_mode: SourceMode::Manual,
            range_refs: vec!["borrowed-range".to_string()],
        };
        let mut wanted = Vec::new();
        collect_repair_range_refs(&repair, &mut wanted);
        assert!(wanted.iter().any(|id| id == "person-boundary"));
        assert!(wanted.iter().any(|id| id == "glass-protection"));
        assert!(wanted.iter().any(|id| id == "borrowed-range"));
    }

    #[test]
    fn v312_non_area_shape_has_no_range_refs() {
        let shape = RepairShape::Circle {
            center: lumicraft_core::GradientEnd { x: 1.0, y: 1.0 },
            radius: 4.0,
            feather: 0.0,
        };
        let mut wanted = Vec::new();
        collect_shape_range_refs(&shape, &mut wanted);
        assert_eq!(wanted, Vec::<String>::new());
    }
}
