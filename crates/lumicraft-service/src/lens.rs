//! C21 · 镜头虚化的服务侧绑定：从档库按确认方案加载深度对象，核对后装配成
//! 核心可执行的 [`LensOps`]；栅格字节按 checked 实长预租，租约随附件最后持有者归还。
//! 不读取活态候选、不重估深度、不按路径找料。

use std::sync::Arc;

use lumicraft_core::{DEPTH_OBJECT_VERSION, ImagingSnapshot, LensBlurRef, LensOps};

use crate::EditorService;
use crate::budget::{BudgetKind, BudgetLease};
use crate::error::ServiceError;

/// 一份已冻结的深度附件：核心算子 + 栅格字节租约。
#[derive(Debug, Clone)]
pub struct LensAttachment {
    pub ops: LensOps,
    #[allow(dead_code, reason = "租约只在持有期内生效，随票移交到最后持有者退出")]
    pub(crate) _lease: Arc<BudgetLease>,
}

impl PartialEq for LensAttachment {
    fn eq(&self, other: &Self) -> bool {
        self.ops == other.ops
    }
}

impl EditorService {
    /// C33 T08 · 散景执行回执：每次实际派工记一条内存 trace（后端身份、目标类别、
    /// 输出尺寸），供门控诊断导出核对"已交付散景项由同一执行标识完成"。
    /// 不进成像身份、不改控制流；合法旁路（无生效散景）不产生事件。
    pub(crate) fn emit_lens_exec_receipt(
        &self,
        plan: &lumicraft_core::RenderPlan,
        route: &'static str,
        width: u32,
        height: u32,
        ctx: crate::trace::TraceContext,
    ) {
        let backend =
            lumicraft_core::current_lens_kernel_identity().unwrap_or_else(|| "cpu".to_string());
        let target = match plan.target {
            lumicraft_core::RenderTarget::Full => "full",
            lumicraft_core::RenderTarget::Fit { .. } => "fit",
            lumicraft_core::RenderTarget::Region(_) => "region",
        };
        let detail =
            format!("route={route} backend={backend} target={target} out={width}x{height}");
        self.trace().emit("lens-exec", ctx, 0, &detail);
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
        Ok(Some(LensAttachment { ops, _lease: lease }))
    }
}
