//! C21 · 镜头虚化的服务侧绑定：从档库按确认方案加载深度对象，核对后装配成
//! 核心可执行的 [`LensOps`]；栅格字节按 checked 实长预租，租约随附件最后持有者归还。
//! 不读取活态候选、不重估深度、不按路径找料。

use std::sync::Arc;

use crate::trace::{TraceContext, TraceLog};
use lumicraft_core::lens_exec::{CapturedLensCore, capture_lens_core};
use lumicraft_core::{DEPTH_OBJECT_VERSION, ImagingSnapshot, LensBlurRef, LensOps, RenderTarget};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::EditorService;
use crate::budget::{BudgetKind, BudgetLease};
use crate::error::ServiceError;

/// 一份已冻结的深度附件：核心算子 + 栅格字节租约。
#[derive(Debug, Clone)]
pub struct LensAttachment {
    pub ops: LensOps,
    pub(crate) policy: LensPolicy,
    #[allow(dead_code, reason = "租约只在持有期内生效，随票移交到最后持有者退出")]
    pub(crate) _lease: Arc<BudgetLease>,
}

/// V3-21 · 自动景深的已冻结 v2 深度附件：核心算子 + 栅格字节租约。
#[derive(Debug, Clone)]
pub struct PhotoBlurDepthAttachment {
    pub ops: LensOps,
    #[allow(dead_code, reason = "租约只在持有期内生效，随执行持有者退出")]
    pub(crate) _lease: Arc<BudgetLease>,
}

impl PartialEq for PhotoBlurDepthAttachment {
    fn eq(&self, other: &Self) -> bool {
        self.ops == other.ops
    }
}

impl PartialEq for LensAttachment {
    fn eq(&self, other: &Self) -> bool {
        self.ops == other.ops && self.policy == other.policy
    }
}

/// An immutable production strategy, not a parameter/version in the photo.
/// Portable references and kernel injection remain usable in diagnostic tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LensPolicy {
    Diagnostic,
    Required(Option<String>),
}

impl LensPolicy {
    fn offered() -> Self {
        if lumicraft_core::is_lens_backend_required() {
            Self::Required(lumicraft_core::lens_kernel_identity())
        } else {
            Self::Diagnostic
        }
    }

    pub(crate) fn check(&self) -> Result<(), ServiceError> {
        self.check_backend(lumicraft_core::current_lens_kernel_identity().as_deref())
    }

    fn check_backend(&self, backend: Option<&str>) -> Result<(), ServiceError> {
        match (self, backend) {
            (Self::Diagnostic, _) => Ok(()),
            (Self::Required(Some(pinned)), Some(now))
                if pinned == now && now.starts_with("lens-kernel:metal:") =>
            {
                Ok(())
            }
            _ => Err(ServiceError::Fault("lens_unavailable")),
        }
    }
}

pub(crate) fn check_frozen_backend(lens: Option<&LensAttachment>) -> Result<(), ServiceError> {
    lens.map_or(Ok(()), |lens| lens.policy.check())
}

// IDs identify executions even when the same request races on two threads.
// The bounded TraceLog is process-local (do not pair IDs across sessions).
static NEXT_EXECUTION: AtomicU64 = AtomicU64::new(1);

pub(crate) struct LensTrace {
    ctx: TraceContext,
    spec: Value,
}

#[derive(Debug, Clone)]
pub(crate) struct LensReceipt {
    ctx: TraceContext,
    detail: String,
}

impl LensReceipt {
    pub(crate) fn delivered(&self, trace: &TraceLog, phase: &'static str) {
        // The identical detail (including execution ID) connects to the producer.
        trace.emit(phase, self.ctx.clone(), 0, &self.detail);
    }
}

impl LensTrace {
    pub(crate) fn capture<T>(trace: Option<&Self>, f: impl FnOnce() -> T) -> (T, CapturedLensCore) {
        if trace.is_some() {
            capture_lens_core(f)
        } else {
            (f(), CapturedLensCore::None)
        }
    }

    pub(crate) fn finish(
        mut self,
        trace: &TraceLog,
        effective: bool,
        out: (u32, u32),
        core: CapturedLensCore,
    ) -> LensReceipt {
        let stage = match (effective, core) {
            (
                true,
                CapturedLensCore::Whole {
                    backend,
                    width,
                    height,
                },
            ) => {
                self.spec["outcome"] = json!("completed");
                self.spec["core"] =
                    json!({"backend": backend, "width": width, "height": height, "completed": 1});
                "lens-exec"
            }
            (false, CapturedLensCore::None) => {
                self.spec["outcome"] = json!("bypass");
                "lens-bypass"
            }
            _ => {
                self.spec["outcome"] = json!("unverified");
                "lens-unverified"
            }
        };
        self.spec["output"] = json!({"width": out.0, "height": out.1});
        let receipt = LensReceipt {
            ctx: self.ctx,
            detail: self.spec.to_string(),
        };
        receipt.delivered(trace, stage);
        receipt
    }
}

impl EditorService {
    /// C33 T08: only build diagnostic metadata when C23 tracing is enabled.
    pub(crate) fn lens_trace(
        &self,
        ctx: TraceContext,
        route: &'static str,
        plan_id: &str,
        revision: u64,
        target: RenderTarget,
        ticket: impl FnOnce() -> Value,
    ) -> Option<LensTrace> {
        if !self.observe_log().enabled() {
            return None;
        }
        let target = match target {
            RenderTarget::Full => json!({"mode": "full"}),
            RenderTarget::Fit { width, height } => {
                json!({"mode": "fit", "width": width, "height": height})
            }
            RenderTarget::Region(r) => {
                json!({"mode": "region", "x": r.x, "y": r.y, "width": r.width, "height": r.height})
            }
            RenderTarget::Scaled {
                region,
                width,
                height,
            } => json!({
                "mode": "scaled", "x": region.x, "y": region.y,
                "regionWidth": region.width, "regionHeight": region.height,
                "outWidth": width, "outHeight": height,
            }),
        };
        let execution = NEXT_EXECUTION.fetch_add(1, Ordering::Relaxed);
        Some(LensTrace {
            ctx,
            spec: json!({"execution": execution, "route": route, "ticket": ticket(),
                                          "planId": plan_id, "revision": revision, "target": target}),
        })
    }

    /// 按确切方案解析镜头虚化深度附件；无生效段返回 `None`（旧链完全不变）。
    ///
    /// 生效段必须有可核对的深度对象；坏档、缺件或绑定不符明确失败，不退化成平面深度。
    ///
    /// # Errors
    /// 深度对象缺失、损坏、版本/绑定不符或额度不足。
    pub fn resolve_lens_attachment(
        &self,
        snapshot: &ImagingSnapshot,
    ) -> Result<Option<LensAttachment>, ServiceError> {
        let Some(slot) = snapshot.lens_blur.as_ref() else {
            return Ok(None);
        };
        if !slot.is_effective() {
            // 合法停用/零强度：不解析对象，保留设置。
            return Ok(None);
        }
        slot.validate()
            .map_err(|_| ServiceError::Fault("depth.segment"))?;
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let stored = archive
            .load_depth_object(&slot.object_id)?
            .ok_or(ServiceError::Fault("depth.object_missing"))?;
        let reference = &stored.reference;
        if reference.version != DEPTH_OBJECT_VERSION {
            return Err(ServiceError::Fault("depth.object_version"));
        }
        let expected: LensBlurRef =
            slot.expected_ref(&reference.source_hex, &reference.develop_key);
        stored
            .binding(&expected)
            .map_err(|_| ServiceError::Fault("depth.object_binding"))?;
        // 按 checked 实长预租栅格字节，先租后移交。
        let bytes = u64::try_from(stored.raster.len())
            .map_err(|_| ServiceError::Budget("depth_raster_overflow"))?;
        let lease = Arc::new(self.budget.try_acquire(BudgetKind::External, bytes)?);
        let ops = LensOps {
            raster: stored.raster,
            rect: reference.rect,
            source_width: reference.source_width,
            source_height: reference.source_height,
            focus_x: slot.focus_x,
            focus_y: slot.focus_y,
            focus_depth: slot.focus_depth,
            strength_percent: slot.strength_percent,
            interpretation: slot.interpretation,
            content_identity: reference.identity(),
        };
        Ok(Some(LensAttachment {
            ops,
            policy: LensPolicy::offered(),
            _lease: lease,
        }))
    }
}

/// The retained output and the only auxiliary allowance that survives until
/// the last consumer (row encoding). Both were acquired before production.
pub(crate) struct LensResultWork {
    pub(crate) pixels: BudgetLease,
    _rows: Option<BudgetLease>,
}

pub(crate) struct LensWork {
    retained: LensResultWork,
    scratch: BudgetLease,
    window: Option<BudgetLease>,
}

impl LensWork {
    pub(crate) fn execute<T, E>(
        self,
        f: impl FnOnce() -> Result<T, E>,
    ) -> Result<(T, LensResultWork), E> {
        let produced = crate::lens_metal::with_window_grant(self.window, f)?;
        drop(self.scratch);
        Ok((produced, self.retained))
    }
}

/// Quantities for a single lens ticket's sequential decode, prefix, core and
/// post-core phases. Persistent buffers and independent native allocations
/// are split out, not counted as free during those phases.
struct LensEnvelope {
    output: u64,
    host_scratch: u64,
    metal: u64,
}

impl LensEnvelope {
    fn prepare(
        plan: &lumicraft_core::RenderPlan,
        source: lumicraft_core::Extent,
    ) -> Result<Self, ServiceError> {
        use lumicraft_core::{ExecError, RenderTarget};
        let full = plan.geometry(source)?.output();
        let target = plan.output_extent(source)?;
        let bytes = crate::ResourceBudget::estimate_work_bytes;
        let o_frame = bytes(full.width, full.height)?;
        let output = bytes(target.width, target.height)?;
        let source_work = bytes(source.width, source.height)?;
        let add = |a: u64, b: u64| a.checked_add(b).ok_or(ExecError::Overflow);
        let binding = plan.recipe().composition();
        let prefix_scratch = add(
            lumicraft_core::warp_source_stage_bytes(plan)?,
            // The composed prefix may hold a cutout copy while producing O.
            if binding.is_some_and(|b| b.subject.is_some()) {
                source_work
            } else {
                0
            },
        )?;
        let prefix_scratch = add(
            prefix_scratch,
            if plan.recipe().has_effective_warp() || !plan.framing().is_neutral() {
                // A full O reprojection can read a full S work window.
                source_work
            } else {
                0
            },
        )?;
        let backend = lumicraft_core::current_lens_kernel_identity();
        let metal = if backend
            .as_ref()
            .is_some_and(|name| name.starts_with("lens-kernel:metal:"))
        {
            crate::lens_metal::lens_work_window_bytes(full.width, full.height)
                .ok_or(ExecError::Overflow)?
        } else {
            0
        };
        // Depth and neutral guide are both f32. Portable CPU also takes an
        // immutable RGBA snapshot, unlike the rolling Metal window.
        let fields = add(
            o_frame / 2,
            if backend.is_none()
                || backend
                    .as_ref()
                    .is_some_and(|name| !name.starts_with("lens-kernel:metal:"))
            {
                o_frame
            } else {
                0
            },
        )?;
        let film = plan.film_ops().map_or(Ok(0), |ops| {
            lumicraft_core::film_scratch_bytes(full.width, full.height, ops)
                .map_err(|_| ExecError::Overflow)
        })?;
        let placement = if plan.placed_photo() { o_frame } else { 0 };
        let resample = match plan.target {
            RenderTarget::Full => 0,
            RenderTarget::Fit { .. } if target == full => 0,
            _ => lumicraft_core::target_temp_bytes(&plan.target, (full.width, full.height))?,
        };
        let host_peak = add(
            o_frame,
            prefix_scratch
                .max(fields)
                .max(film)
                .max(placement)
                .max(resample),
        )?;
        let host_scratch = host_peak.checked_sub(output).ok_or(ExecError::Overflow)?;
        Ok(Self {
            output,
            host_scratch,
            metal,
        })
    }
}

impl EditorService {
    /// V3-21 · 从档库按确认方案解析自动景深的 v2 深度对象为可执行算子。
    ///
    /// 自动景深生效且引用了对象时加载；手工景深/仅动态模糊/未生效时返回 `None`
    /// （不构造假深度）。解释版本、来源与显影键按段引用逐项核对，坏行 fail closed。
    ///
    /// # Errors
    /// 段坏、对象缺失/版本不符/绑定不符、预算不足或档库不可用。
    pub fn resolve_photo_blur_depth(
        &self,
        snapshot: &ImagingSnapshot,
    ) -> Result<Option<PhotoBlurDepthAttachment>, ServiceError> {
        use lumicraft_core::{DEPTH_INTERPRETATION_V2, DEPTH_OBJECT_VERSION_V2};
        let Some(segment) = snapshot.photo_blur.as_ref() else {
            return Ok(None);
        };
        let Some(dof) = segment.depth.as_ref() else {
            return Ok(None);
        };
        if !dof.needs_depth() {
            return Ok(None);
        }
        let depth_ref = dof
            .depth_ref
            .as_ref()
            .ok_or(ServiceError::Fault("depth.segment"))?;
        if depth_ref.version != DEPTH_OBJECT_VERSION_V2
            || depth_ref.interpretation != DEPTH_INTERPRETATION_V2
        {
            return Err(ServiceError::Fault("depth.object_version"));
        }
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let stored = archive
            .load_depth_object(&depth_ref.object_id)?
            .ok_or(ServiceError::Fault("depth.object_missing"))?;
        if stored.reference.version != DEPTH_OBJECT_VERSION_V2
            || stored.reference.interpretation != DEPTH_INTERPRETATION_V2
            || stored.reference.source_hex != depth_ref.source_hex
            || stored.reference.develop_key != depth_ref.develop_key
            || stored.reference.content_hex != depth_ref.content_hex
        {
            return Err(ServiceError::Fault("depth.object_binding"));
        }
        let bytes = u64::try_from(stored.raster.len())
            .map_err(|_| ServiceError::Budget("depth_raster_overflow"))?;
        let lease = Arc::new(self.budget.try_acquire(BudgetKind::External, bytes)?);
        let ops = LensOps {
            raster: stored.raster,
            rect: stored.reference.rect,
            source_width: stored.reference.source_width,
            source_height: stored.reference.source_height,
            focus_x: dof.focus_x,
            focus_y: dof.focus_y,
            focus_depth: dof.focus_depth,
            // 两侧强度由段参数经 PhotoBlurOps 施加；这里只提供深度场载体。
            strength_percent: 100,
            interpretation: depth_ref.interpretation,
            content_identity: depth_ref.content_hex.clone(),
        };
        Ok(Some(PhotoBlurDepthAttachment { ops, _lease: lease }))
    }

    /// Acquire all known lens Work bytes as one atomic reservation BEFORE
    /// decoding or producing a frame. Ordinary decode samples last only for
    /// decode, so the very same scratch allowance covers them and (later) the
    /// core/target temporaries, without an unreserved window in between.
    pub(crate) fn prepare_lens_work(
        &self,
        source: &crate::SourceRef,
        bytes: &crate::VerifiedBytes,
        plan: &lumicraft_core::RenderPlan,
        rows: u64,
    ) -> Result<(Arc<crate::CachedImage>, LensWork), ServiceError> {
        use crate::{ResourceBudget, lock};
        let extent = lumicraft_core::Extent::new(source.effective_size.0, source.effective_size.1);
        let envelope = LensEnvelope::prepare(plan, extent)?;
        let input_bytes = ResourceBudget::estimate_work_bytes(extent.width, extent.height)?;
        let cached = lock(&self.cache)?.get(&plan.develop_key());
        let decode = if cached.is_none() {
            self.work_peak_bytes(source)?.saturating_sub(input_bytes)
        } else {
            0
        };
        let scratch_bytes = envelope.host_scratch.max(decode);
        let phase_bytes = envelope
            .output
            .checked_add(scratch_bytes)
            .and_then(|n| n.checked_add(envelope.metal))
            .and_then(|n| n.checked_add(rows))
            .ok_or(ServiceError::Budget("lens_work_overflow"))?;
        // Even a warm input keeps its own Work allowance while we produce.
        let peak = phase_bytes
            .checked_add(input_bytes)
            .ok_or(ServiceError::Budget("lens_work_overflow"))?;
        if peak > self.budget.config().max_work_bytes {
            return Err(ServiceError::BudgetOverLimit("work"));
        }
        let requested = if cached.is_none() { peak } else { phase_bytes };
        lock(&self.cache)?.reserve(requested);
        let mut grant = self
            .budget
            .reserve(&[(BudgetKind::Work, requested)])
            .inspect_err(|error| {
                self.emit_work_reject("lens.producer", requested, error);
            })?;
        let take = |grant: &mut crate::budget::Reservation, n| grant.take(BudgetKind::Work, n);
        let scratch = take(&mut grant, scratch_bytes)?;
        let pixels = take(&mut grant, envelope.output)?;
        let window = (envelope.metal != 0)
            .then(|| take(&mut grant, envelope.metal))
            .transpose()?;
        let row_lease = (rows != 0).then(|| take(&mut grant, rows)).transpose()?;
        let input = if let Some(image) = cached {
            image
        } else {
            self.develop_with_lease(source, bytes, plan, take(&mut grant, input_bytes)?)?
        };
        Ok((
            input,
            LensWork {
                retained: LensResultWork {
                    pixels,
                    _rows: row_lease,
                },
                scratch,
                window,
            },
        ))
    }
}

#[cfg(test)]
mod policy_tests {
    use super::*;

    #[test]
    fn production_retry_accepts_only_the_same_available_metal_resource() {
        let old = "lens-kernel:metal:original:mlib9";
        let policy = LensPolicy::Required(Some(old.into()));
        assert!(policy.check_backend(Some(old)).is_ok());
        assert!(policy.check_backend(None).is_err());
        assert!(policy.check_backend(Some("lens-kernel:cpu:1")).is_err());
        assert!(
            policy
                .check_backend(Some("lens-kernel:metal:changed:mlib9"))
                .is_err()
        );
        assert!(LensPolicy::Required(None).check_backend(Some(old)).is_err());
    }
}
