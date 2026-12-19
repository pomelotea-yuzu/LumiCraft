//! V3-14 · 2.2：点选物体——把前景桥分离实例的落点命中结果确认成自动选区覆盖对象。
//!
//! 命中判定在 core 的 `hit_test_object`（重叠改选、只命中背景拒绝）；本模块负责把
//! 命中实例的规范覆盖（S 坐标）写成 `auto_object` 范围对象，供挂 `Automatic(Object)`。
//! 纯逻辑用合成实例测试，无需真机 Vision。

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "实例栅格尺寸远小于 2^24，坐标先钳到源范围"
)]

use std::sync::Arc;

use lumicraft_core::{
    AUTO_REGION_RULE_VERSION, AnalysisRequestKey, AutoSelectKind, CoverageMap, CoverageRect,
    RANGE_GEOMETRY_VERSION, RANGE_OBJECT_SCHEMA_VERSION, RangeKind, RangeObjectRef,
    hit_test_object,
};
use serde::Serialize;

use crate::analysis::{AnalysisDecision, AnalysisTicket};
use crate::archive::StoredRangeObject;
use crate::budget::{BudgetKind, BudgetLease};
use crate::error::ServiceError;
use crate::manual_mask_range::RangeConfirmWire;

/// 一处实例的展示投影：只传临时编号与覆盖摘要，不上传样点。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ObjectInstanceWire {
    pub id: u32,
    pub coverage_id: String,
    pub fraction: f32,
}

/// 请求回执：所见候选必须以 `key` 回传，确认时按代次核对。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ObjectDetectionWire {
    pub key: String,
    pub instances: Vec<ObjectInstanceWire>,
    pub provider: &'static str,
}

/// 当前代次的前景分离候选集。
#[derive(Debug, Clone)]
pub(crate) struct ObjectCandidateSet {
    pub(crate) ticket: AnalysisTicket,
    pub(crate) key: AnalysisRequestKey,
    pub(crate) instances: Vec<ObjectInstance>,
    pub(crate) _leases: Vec<Arc<BudgetLease>>,
}

#[derive(Debug, Default)]
pub(crate) struct ObjectSlot {
    pub(crate) candidate: Option<ObjectCandidateSet>,
}

const OBJECT_RESULT_TYPE: &str = "auto.object.v1";
const OBJECT_PROVIDER: &str = "vision.foreground.instances.v1";

/// 一处前景分离实例的规范覆盖（已映射回 S 坐标）。
#[derive(Debug, Clone)]
pub struct ObjectInstance {
    /// 实例临时编号（仅本次命中，不进存档）。
    pub id: u32,
    pub coverage: Arc<CoverageMap>,
}

/// 原生桥回传的原始实例样点（模型网格坐标，尚未映射回 S）。
#[derive(Debug, Clone)]
pub struct RawObjectInstance {
    pub id: u32,
    pub width: u32,
    pub height: u32,
    pub samples: Vec<f32>,
}

/// 原生桥回调：逐实例追加一份样点，不覆盖（与 `collect_sky` 的单缓冲不同）。
#[allow(unsafe_code)]
unsafe extern "C" fn collect_object_instance(
    instance: u32,
    width: u32,
    height: u32,
    samples: *const f32,
    ctx: *mut std::ffi::c_void,
) {
    if samples.is_null() || ctx.is_null() {
        return;
    }
    let ctx = unsafe { &mut *(ctx.cast::<Vec<RawObjectInstance>>()) };
    let count = (width as usize).saturating_mul(height as usize);
    let borrowed = unsafe { std::slice::from_raw_parts(samples, count) };
    ctx.push(RawObjectInstance {
        id: instance,
        width,
        height,
        samples: borrowed.to_vec(),
    });
}

/// 前景分离实例的临时上限（有界，不随画面物体数无限增长）。
pub const MAX_OBJECT_INSTANCES: u32 = 8;

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
#[link(name = "lc_vision_bridge", kind = "static")]
unsafe extern "C" {
    fn lc_vision_foreground_instances(
        rgba: *const u8,
        width: u32,
        height: u32,
        max_instances: u32,
        callback: unsafe extern "C" fn(u32, u32, u32, *const f32, *mut std::ffi::c_void),
        ctx: *mut std::ffi::c_void,
        out_count: *mut u32,
    ) -> i32;
}

/// 调用本机前景桥取分离实例（只在本机可用；非 macOS 或平台不可用返回错误）。
///
/// 只吃已方向校正的 SDR RGBA 代理，不读屏幕、不上传照片；返回模型网格的原始实例，
/// 由 `map_object_instances` 映射回 S。返回码语义：1=不可用、2=无结果、5=坏栅格。
///
/// # Errors
/// 平台不可用、无实例或桥返回失败码。
#[allow(unsafe_code)]
pub fn request_foreground_instances(
    proxy: &crate::person::ProxyImage,
) -> Result<Vec<RawObjectInstance>, ServiceError> {
    #[cfg(target_os = "macos")]
    {
        let mut raw = Vec::new();
        let mut count = 0u32;
        let code = unsafe {
            lc_vision_foreground_instances(
                proxy.rgba.as_ptr(),
                proxy.width,
                proxy.height,
                MAX_OBJECT_INSTANCES,
                collect_object_instance,
                std::ptr::from_mut(&mut raw).cast::<std::ffi::c_void>(),
                std::ptr::from_mut(&mut count),
            )
        };
        match code {
            0 => Ok(raw),
            1 => Err(ServiceError::Fault("object.provider_unavailable")),
            2 => Err(ServiceError::Fault("object.no_result")),
            5 => Err(ServiceError::Fault("object.invalid_result")),
            _ => Err(ServiceError::Fault("object.provider_failed")),
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (proxy, &collect_object_instance as *const _);
        Err(ServiceError::Fault("object.provider_unavailable"))
    }
}

/// 把原生桥回传的分离实例样点映射回源 S 网格。
///
/// `proxy` 是原始代理尺寸，`source` 是源尺寸；每个实例的样点栅格按同一比例回投到
/// 源全幅（实例栅格通常与代理同尺寸）。样点数不符或尺寸为零的实例跳过（不猜测）。
#[must_use]
pub fn map_object_instances(
    raw: &[RawObjectInstance],
    proxy: (u32, u32),
    source: (u32, u32),
    request_key: &lumicraft_core::AnalysisRequestKey,
) -> Vec<ObjectInstance> {
    use lumicraft_core::{RangeKind, build_range_coverage};
    let mut out = Vec::new();
    for instance in raw {
        if instance.width == 0 || instance.height == 0 {
            continue;
        }
        let expected = (instance.width as usize).saturating_mul(instance.height as usize);
        if instance.samples.len() != expected {
            continue;
        }
        let rect = crate::person::map_rect(
            CoverageRect {
                x0: 0,
                y0: 0,
                x1: instance.width,
                y1: instance.height,
            },
            proxy,
            source,
        );
        if rect.x0 >= rect.x1 || rect.y0 >= rect.y1 {
            continue;
        }
        let reference = RangeObjectRef {
            object_id: format!("obj-{}", instance.id),
            kind: RangeKind::Auto(AutoSelectKind::Object),
            schema: RANGE_OBJECT_SCHEMA_VERSION,
            source_hex: request_key.source_hex.clone(),
            source_size: source,
            rect,
            width: instance.width,
            height: instance.height,
            content_id: String::new(),
            geometry_interpretation: RANGE_GEOMETRY_VERSION,
            object_version: AUTO_REGION_RULE_VERSION,
        };
        let Ok(coverage) = build_range_coverage(
            &reference,
            instance.width,
            instance.height,
            instance.samples.clone().into(),
        ) else {
            continue;
        };
        let mut reference = reference;
        reference.content_id = coverage.content_id().to_string();
        // 用带内容摘要的引用重建覆盖，确保 id/几何/摘要自洽。
        let Ok(coverage) = build_range_coverage(
            &reference,
            instance.width,
            instance.height,
            instance.samples.clone().into(),
        ) else {
            continue;
        };
        out.push(ObjectInstance {
            id: instance.id,
            coverage: Arc::new(coverage),
        });
    }
    out
}

/// 对落点处的实例覆盖权重做命中判定，返回被选实例的序号（非实例 id）。
/// `current` 为当前已选序号时重复点同一处循环改选；只命中背景返回 `None`。
#[must_use]
pub fn hit_instance(
    instances: &[ObjectInstance],
    x: f32,
    y: f32,
    current: Option<usize>,
) -> Option<usize> {
    let weights: Vec<f32> = instances
        .iter()
        .map(|instance| instance.coverage.weight_at(x, y))
        .collect();
    hit_test_object(&weights, current)
}

/// 把已映射的实例投影成只含 id/摘要的回执，不上传样点。
fn object_wire(key: &AnalysisRequestKey, instances: &[ObjectInstance]) -> ObjectDetectionWire {
    ObjectDetectionWire {
        key: key.identity(),
        instances: instances
            .iter()
            .map(|instance| ObjectInstanceWire {
                id: instance.id,
                coverage_id: instance.coverage.content_id().to_string(),
                fraction: instance
                    .coverage
                    .samples()
                    .iter()
                    .copied()
                    .fold(0.0f32, f32::max),
            })
            .collect(),
        provider: OBJECT_PROVIDER,
    }
}

impl crate::EditorService {
    /// V3-14/2.2：请求当前显影底图上的前景分离实例。
    ///
    /// 走与主体／天空一致的分析代次门：同键复用、异键在途拒绝、切图换版本后旧候选失效。
    /// 只在本机 Vision 可用时产出；不读屏幕，不上传。
    ///
    /// # Errors
    /// 无会话、平台不可用、预算不足、代次失效或桥返回失败。
    pub fn request_object_candidates(&self) -> Result<ObjectDetectionWire, ServiceError> {
        // 1) 生成与显影输入/尺寸/资源版本绑定的请求键。
        let version = OBJECT_PROVIDER.to_string();
        let (key, decision, session) = {
            let mut state = crate::lock(&self.state)?;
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
            let upstream = snapshot.upstream_only();
            upstream.validate_params()?;
            let mut key = crate::analysis::canonical_request(
                upstream.source.as_hex(),
                &upstream.develop_key(),
                session.source.effective_size,
                &version,
            );
            key.result_type = OBJECT_RESULT_TYPE.to_string();
            let activation = state.activation_id;
            let decision = state.analysis.request(key.clone(), activation);
            (key, decision, session)
        };
        let ticket = match decision {
            AnalysisDecision::Ready(ticket) => {
                let slot = crate::lock(&self.object_slot)?;
                let set = slot
                    .candidate
                    .as_ref()
                    .filter(|set| set.ticket == ticket)
                    .ok_or(ServiceError::Stale("object.candidates"))?;
                return Ok(object_wire(&set.key, &set.instances));
            }
            AnalysisDecision::BusyTicket(_) | AnalysisDecision::Busy(_) => {
                return Err(ServiceError::Busy("object.analysis"));
            }
            AnalysisDecision::Start(ticket) => ticket,
        };
        // 2) 有界工作位。
        let admit_key = format!("object:{}", key.identity());
        let _permit = match self.admit_task(
            crate::TaskClass::Analysis,
            admit_key,
            Vec::new(),
            crate::TaskPriority::Normal,
            std::time::Duration::from_secs(2),
        ) {
            Ok(permit) => permit,
            Err(error) => {
                let _ = crate::lock(&self.state)?
                    .analysis
                    .finish(&ticket, Err(error.stable_code()));
                return Err(error);
            }
        };
        // 3) 显影底图 → 代理 → 前景桥 → 映射回 S。
        let outcome = self.prepare_object_work(&session, &ticket, &key);
        match outcome {
            Ok((instances, leases)) => {
                let accepted = {
                    let mut state = crate::lock(&self.state)?;
                    let accepted = state.analysis.finish(&ticket, Ok(()));
                    if accepted {
                        crate::lock(&self.object_slot)?.candidate = Some(ObjectCandidateSet {
                            ticket: ticket.clone(),
                            key: key.clone(),
                            instances,
                            _leases: leases,
                        });
                    }
                    accepted
                };
                if !accepted {
                    return Err(ServiceError::Stale("object.generation"));
                }
                let slot = crate::lock(&self.object_slot)?;
                let set = slot
                    .candidate
                    .as_ref()
                    .ok_or(ServiceError::Stale("object.candidates"))?;
                Ok(object_wire(&set.key, &set.instances))
            }
            Err(error) => {
                let reason = error.stable_code();
                let _ = crate::lock(&self.state)?
                    .analysis
                    .finish(&ticket, Err(reason));
                Err(error)
            }
        }
    }

    /// 构造代理并调用前景分离桥，返回已映射回 S 的实例与租约。
    fn prepare_object_work(
        &self,
        session: &Arc<crate::Session>,
        ticket: &AnalysisTicket,
        key: &AnalysisRequestKey,
    ) -> Result<(Vec<ObjectInstance>, Vec<Arc<BudgetLease>>), ServiceError> {
        let snapshot = self.snapshot_of_confirmed()?;
        let plan = lumicraft_core::RenderPlan::compile(
            &snapshot.upstream_only(),
            lumicraft_core::RenderTarget::Full,
        )?;
        if plan.develop_key() != key.develop_key {
            return Err(ServiceError::Stale("object.develop"));
        }
        let bytes = session.verified()?;
        let working = self.working_for(&session.source, &bytes, &plan)?;
        let size = (working.image.width(), working.image.height());
        if size != key.source_size {
            return Err(ServiceError::Stale("object.source_size"));
        }
        let srgb = lumicraft_io::to_srgb8(
            &working.image,
            lumicraft_io::AlphaHandling::FlattenOnLinearWhite,
        );
        let proxy = crate::person::downscale(&srgb);
        let proxy_bytes = u64::from(proxy.width)
            .checked_mul(u64::from(proxy.height))
            .and_then(|n| n.checked_mul(4))
            .ok_or(ServiceError::Budget("object_proxy_overflow"))?;
        let proxy_lease = Arc::new(self.budget.try_acquire(BudgetKind::External, proxy_bytes)?);
        let raw = request_foreground_instances(&proxy)?;
        let raw_bytes = raw
            .iter()
            .try_fold(0u64, |acc, inst| {
                let bytes = u64::from(inst.width)
                    .checked_mul(u64::from(inst.height))
                    .and_then(|n| n.checked_mul(std::mem::size_of::<f32>() as u64))?;
                acc.checked_add(bytes)
            })
            .ok_or(ServiceError::Budget("object_result_overflow"))?;
        let result_lease = Arc::new(self.budget.try_acquire(BudgetKind::External, raw_bytes)?);
        let instances = map_object_instances(&raw, (proxy.width, proxy.height), size, key);
        let _ = ticket; // 代次由调用方的 analysis.finish 核对。
        if instances.is_empty() {
            return Err(ServiceError::Fault("object.no_instances"));
        }
        Ok((instances, vec![proxy_lease, result_lease]))
    }

    /// V3-14/2.2：对所见候选做落点命中。`seen` 必须是请求回执的 key。
    ///
    /// # Errors
    /// 无候选、代次失效、所见 key 不符或落点无效。
    pub fn hit_object(
        &self,
        x: f32,
        y: f32,
        current: Option<usize>,
        seen: &str,
    ) -> Result<Option<usize>, ServiceError> {
        if !x.is_finite() || !y.is_finite() || x < 0.0 || y < 0.0 {
            return Err(ServiceError::Fault("object.bad_point"));
        }
        let state = crate::lock(&self.state)?;
        let slot = crate::lock(&self.object_slot)?;
        let set = slot
            .candidate
            .as_ref()
            .filter(|set| {
                set.ticket.activation == state.activation_id
                    && set.ticket.generation == state.analysis.generation
                    && set.key.identity() == seen
            })
            .ok_or(ServiceError::Stale("object.candidates"))?;
        Ok(hit_instance(&set.instances, x, y, current))
    }

    /// V3-14/2.2：把所见候选的命中实例确认成 `auto_object` 范围对象。
    ///
    /// # Errors
    /// 无候选、代次失效、所见 key 不符、命中序号越界或写档失败。
    pub fn confirm_object(&self, hit: usize, seen: &str) -> Result<RangeConfirmWire, ServiceError> {
        let (instance, _) = self.seen_object(hit, seen)?;
        self.confirm_object_range(&instance)
    }

    /// Show the actual selected instance coverage without confirming it.
    ///
    /// # Errors
    /// The instance is missing or the candidate set no longer belongs to this activation.
    pub fn object_overlay(
        &self,
        hit: usize,
        seen: &str,
    ) -> Result<crate::mask_overlay::MaskOverlay, ServiceError> {
        let (instance, size) = self.seen_object(hit, seen)?;
        Ok(crate::mask_overlay::coverage_overlay(
            size,
            "color",
            |x, y| instance.coverage.weight_at(x, y),
        ))
    }

    fn seen_object(
        &self,
        hit: usize,
        seen: &str,
    ) -> Result<(ObjectInstance, (u32, u32)), ServiceError> {
        let state = crate::lock(&self.state)?;
        let slot = crate::lock(&self.object_slot)?;
        let set = slot
            .candidate
            .as_ref()
            .filter(|set| {
                set.ticket.activation == state.activation_id
                    && set.ticket.generation == state.analysis.generation
                    && set.key.identity() == seen
            })
            .ok_or(ServiceError::Stale("object.candidates"))?;
        set.instances
            .get(hit)
            .cloned()
            .map(|instance| (instance, set.key.source_size))
            .ok_or(ServiceError::Fault("object.bad_hit"))
    }

    /// 把命中实例的覆盖写成 `auto_object` 范围对象。
    ///
    /// `instance` 是命中实例（由 `hit_instance` 选出），其覆盖必须是已映射回 S 的规范覆盖。
    ///
    /// # Errors
    /// 无会话、无档库或写失败。
    pub fn confirm_object_range(
        &self,
        instance: &ObjectInstance,
    ) -> Result<RangeConfirmWire, ServiceError> {
        use std::sync::atomic::Ordering;
        static OBJECT_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

        let coverage = &instance.coverage;
        let (source_hex, source_size, develop_prefix) = {
            let state = crate::lock(&self.state)?;
            let session = state.session.as_ref().ok_or(ServiceError::NoSession)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            let snapshot = lumicraft_io::snapshot_with_document(
                &session.source,
                ledger.confirmed(),
                ledger.revision(),
            );
            (
                session.source.identity.as_hex(),
                session.source.effective_size,
                snapshot.develop_key(),
            )
        };
        let rect = coverage.rect();
        if rect.x1 > source_size.0 || rect.y1 > source_size.1 {
            return Err(ServiceError::Fault("object_range.outside_source"));
        }
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let object_id = format!(
            "auto-object-{nanos:016x}-{}",
            OBJECT_SEQ.fetch_add(1, Ordering::SeqCst)
        );
        let content_id = coverage.content_id().to_string();
        let reference = RangeObjectRef {
            object_id: object_id.clone(),
            kind: RangeKind::Auto(AutoSelectKind::Object),
            schema: RANGE_OBJECT_SCHEMA_VERSION,
            source_hex,
            source_size,
            rect,
            width: coverage.width(),
            height: coverage.height(),
            content_id: content_id.clone(),
            geometry_interpretation: RANGE_GEOMETRY_VERSION,
            object_version: AUTO_REGION_RULE_VERSION,
        };
        let stored = StoredRangeObject {
            reference,
            samples: coverage.samples().into(),
        };
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        archive
            .put_range_object(&stored)
            .map_err(|_| ServiceError::Fault("object_range.persist"))?;
        Ok(RangeConfirmWire {
            object_id,
            develop_prefix,
            content_id,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumicraft_core::RangeKind;

    fn instance(id: u32, rect: CoverageRect, value: f32) -> ObjectInstance {
        let reference = RangeObjectRef {
            object_id: format!("obj-{id}"),
            kind: RangeKind::Auto(AutoSelectKind::Object),
            schema: RANGE_OBJECT_SCHEMA_VERSION,
            source_hex: "ef".to_string(),
            source_size: (100, 100),
            rect,
            width: rect.width(),
            height: rect.height(),
            content_id: String::new(),
            geometry_interpretation: RANGE_GEOMETRY_VERSION,
            object_version: AUTO_REGION_RULE_VERSION,
        };
        let samples = vec![value; (rect.width() * rect.height()) as usize];
        let coverage = lumicraft_core::build_range_coverage(
            &reference,
            rect.width(),
            rect.height(),
            samples.into(),
        )
        .unwrap();
        ObjectInstance {
            id,
            coverage: Arc::new(coverage),
        }
    }

    #[test]
    fn hit_test_selects_covered_instance_and_rejects_background() {
        let left = instance(
            1,
            CoverageRect {
                x0: 0,
                y0: 0,
                x1: 50,
                y1: 100,
            },
            1.0,
        );
        let right = instance(
            2,
            CoverageRect {
                x0: 50,
                y0: 0,
                x1: 100,
                y1: 100,
            },
            1.0,
        );
        let instances = vec![left, right];
        assert_eq!(hit_instance(&instances, 20.0, 50.0, None), Some(0));
        assert_eq!(hit_instance(&instances, 80.0, 50.0, None), Some(1));
        // 完全背景（此处两实例覆盖都不到阈值外）——用只有半幅覆盖的实例验证未命中。
        let only = vec![instance(
            1,
            CoverageRect {
                x0: 0,
                y0: 0,
                x1: 10,
                y1: 10,
            },
            1.0,
        )];
        assert_eq!(hit_instance(&only, 80.0, 80.0, None), None);
    }

    #[test]
    fn overlapping_instances_cycle_on_repeated_click() {
        // 两实例重叠于同一矩形：第一次选序号 0，再点改选 1。
        let rect = CoverageRect {
            x0: 0,
            y0: 0,
            x1: 100,
            y1: 100,
        };
        let instances = vec![instance(1, rect, 0.7), instance(2, rect, 0.7)];
        assert_eq!(hit_instance(&instances, 50.0, 50.0, None), Some(0));
        assert_eq!(hit_instance(&instances, 50.0, 50.0, Some(0)), Some(1));
        assert_eq!(hit_instance(&instances, 50.0, 50.0, Some(1)), Some(0));
    }
}

#[cfg(test)]
mod mapping_tests {
    use super::*;
    use lumicraft_core::AnalysisRequestKey;

    fn key() -> AnalysisRequestKey {
        AnalysisRequestKey {
            source_hex: "ef".to_string(),
            develop_key: "dev".to_string(),
            source_size: (100, 100),
            result_type: "object".to_string(),
            provider_version: "foreground.rev1".to_string(),
            spec_version: 1,
        }
    }

    #[test]
    fn raw_instances_map_to_source_and_skip_bad() {
        let raw = vec![
            RawObjectInstance {
                id: 1,
                width: 10,
                height: 10,
                samples: vec![1.0; 100],
            },
            RawObjectInstance {
                id: 2,
                width: 10,
                height: 10,
                samples: vec![0.5; 9], // 样点数不符 → 跳过
            },
            RawObjectInstance {
                id: 3,
                width: 0,
                height: 10,
                samples: vec![],
            },
        ];
        let mapped = map_object_instances(&raw, (10, 10), (100, 100), &key());
        assert_eq!(mapped.len(), 1);
        assert_eq!(mapped[0].id, 1);
        assert_eq!(mapped[0].coverage.rect().width(), 100);
        assert_eq!(mapped[0].coverage.weight_at(50.0, 50.0), 1.0);
    }

    #[test]
    fn mapped_instances_hit_test_by_point() {
        let raw = vec![
            RawObjectInstance {
                id: 1,
                width: 10,
                height: 10,
                samples: vec![1.0; 100],
            },
            RawObjectInstance {
                id: 2,
                width: 10,
                height: 10,
                samples: vec![1.0; 100],
            },
        ];
        let mapped = map_object_instances(&raw, (10, 10), (100, 100), &key());
        // 两实例都覆盖全幅且同权重：命中序号 0，再点改选 1。
        assert_eq!(hit_instance(&mapped, 50.0, 50.0, None), Some(0));
        assert_eq!(hit_instance(&mapped, 50.0, 50.0, Some(0)), Some(1));
    }
}
