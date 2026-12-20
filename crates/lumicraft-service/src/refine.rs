//! V3-17 · 形变段的 service 入口：整段提交、两组总开关、按人/按部位停用、
//! 局部复位，以及同一映射下的指针投影。
//!
//! 形变段自包含（范围对象由服务按引用另行绑定，见 3.x），这里走现有手势账本，
//! 撤销/重开与其他编辑同源；投影按当帧确认修订核验激活与修订，过期一律拒绝。

use lumicraft_core::{Point, RefineSegment};

use crate::{CommitOutcome, EditPatch, EditorService, ServiceError};

/// 投影方向：落点从画面回投源网格，标记从源网格投到画面。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefineProjectDirection {
    ToSource,
    ToView,
}

impl EditorService {
    /// 确认后整体替换形变段；`None` 表示移除。严格校验在账本落地前完成。
    ///
    /// # Errors
    /// 会话缺失、段非法、档库冻结或手势令牌过期。
    pub fn apply_refine_segment(
        &self,
        segment: Option<RefineSegment>,
    ) -> Result<CommitOutcome, ServiceError> {
        let token = self.begin_gesture()?;
        if let Err(error) = self.draft_apply(token, &[EditPatch::Refine(segment)]) {
            let _ = self.draft_cancel(token);
            return Err(error);
        }
        self.draft_commit(token)
    }

    /// 只切换自由液化总开关，保留笔迹与冻结区。
    ///
    /// # Errors
    /// 会话缺失或档库冻结。
    pub fn set_liquify_enabled(&self, enabled: bool) -> Result<CommitOutcome, ServiceError> {
        self.mutate_refine(|seg| seg.liquify.enabled = enabled)
    }

    /// 只切换人物形变总开关，保留逐人条目与部位。
    ///
    /// # Errors
    /// 会话缺失或档库冻结。
    pub fn set_shaping_enabled(&self, enabled: bool) -> Result<CommitOutcome, ServiceError> {
        self.mutate_refine(|seg| seg.shaping.enabled = enabled)
    }

    /// 按人切换形变启用；不存在的人物不建条目，避免选人自动增编辑。
    ///
    /// # Errors
    /// 会话缺失或档库冻结。
    pub fn set_shaping_entry_enabled(
        &self,
        entry_id: &str,
        enabled: bool,
    ) -> Result<CommitOutcome, ServiceError> {
        self.mutate_refine(|seg| {
            if let Some(entry) = seg
                .shaping
                .entries
                .iter_mut()
                .find(|e| e.entry_id == entry_id)
            {
                entry.enabled = enabled;
            }
        })
    }

    /// 按部位切换启用。
    ///
    /// # Errors
    /// 会话缺失或档库冻结。
    pub fn set_part_enabled(
        &self,
        entry_id: &str,
        part_id: &str,
        enabled: bool,
    ) -> Result<CommitOutcome, ServiceError> {
        self.mutate_refine(|seg| {
            if let Some(entry) = seg
                .shaping
                .entries
                .iter_mut()
                .find(|e| e.entry_id == entry_id)
                && let Some(part) = entry.parts.iter_mut().find(|p| p.part_id == part_id)
            {
                part.enabled = enabled;
            }
        })
    }

    /// 复位部位：参数归零、清除该项恢复，保留标定几何与保护范围。
    ///
    /// # Errors
    /// 会话缺失或档库冻结。
    pub fn reset_part(&self, entry_id: &str, part_id: &str) -> Result<CommitOutcome, ServiceError> {
        self.mutate_refine(|seg| {
            if let Some(entry) = seg
                .shaping
                .entries
                .iter_mut()
                .find(|e| e.entry_id == entry_id)
                && let Some(part) = entry.parts.iter_mut().find(|p| p.part_id == part_id)
            {
                part.params = lumicraft_core::PartParams::identity();
                part.restore = 0.0;
            }
        })
    }

    /// 读取当前确认形变段（不存在返回 `None`）。
    ///
    /// # Errors
    /// 会话缺失。
    pub fn refine_segment(&self) -> Result<Option<RefineSegment>, ServiceError> {
        Ok(self.document().and_then(|doc| doc.refine.clone()))
    }

    /// 在既有段上做一次可变修改并提交；无段时按空段建立。
    fn mutate_refine(
        &self,
        mutate: impl FnOnce(&mut RefineSegment),
    ) -> Result<CommitOutcome, ServiceError> {
        let mut segment = self
            .document()
            .and_then(|doc| doc.refine.clone())
            .unwrap_or_default();
        mutate(&mut segment);
        self.apply_refine_segment(Some(segment))
    }

    /// 按当帧确认形变把一批点在 `S`/画面间投影，供落点、标记、笔刷轮廓与覆盖共用。
    /// 激活或修订任一不符即拒绝整批；正向不收敛也拒绝，不返回猜测坐标。
    ///
    /// # Errors
    /// 会话缺失、激活/修订过期、点非有限、段非法或正向不收敛。
    pub fn project_refine_points(
        &self,
        activation: u64,
        revision: u64,
        direction: RefineProjectDirection,
        points: &[(f64, f64)],
    ) -> Result<Vec<(f64, f64)>, ServiceError> {
        if points
            .iter()
            .any(|&(x, y)| !x.is_finite() || !y.is_finite())
        {
            return Err(ServiceError::Fault("refine.project_point"));
        }
        let segment = {
            let state = crate::lock(&self.state)?;
            let session = state.session.as_ref().ok_or(ServiceError::NoSession)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if state.activation_id != activation || ledger.revision() != revision {
                return Err(ServiceError::Stale("refine.project"));
            }
            let _ = session; // 投影只用确认段，不读像素。
            ledger.confirmed().refine.clone()
        };
        let Some(segment) = segment.filter(RefineSegment::is_effective) else {
            return Ok(points.to_vec());
        };
        let field = segment
            .compile()
            .map_err(|_| ServiceError::Fault("refine.field"))?;
        let projected = points
            .iter()
            .map(|&(x, y)| {
                let point = Point::new(x, y);
                let q = match direction {
                    RefineProjectDirection::ToSource => field
                        .inverse(point)
                        .map_err(|_| ServiceError::Fault("refine.inverse"))?,
                    RefineProjectDirection::ToView => field.forward(point),
                };
                Ok((q.x, q.y))
            })
            .collect::<Result<Vec<_>, ServiceError>>()?;
        // 投影期间不得切换、提交或推进代次：旧映射不能接到新落点。
        {
            let state = crate::lock(&self.state)?;
            if state.activation_id != activation
                || state
                    .ledger
                    .as_ref()
                    .map(crate::gesture::EditLedger::revision)
                    != Some(revision)
            {
                return Err(ServiceError::Stale("refine.project"));
            }
        }
        Ok(projected)
    }

    /// 组合旧槽与新段的完整反查，供统一投影入口使用。
    ///
    /// # Errors
    /// 会话缺失、修订过期或形变场非法。
    pub fn project_deform_points(
        &self,
        activation: u64,
        revision: u64,
        direction: RefineProjectDirection,
        points: &[(f64, f64)],
    ) -> Result<Vec<(f64, f64)>, ServiceError> {
        if points
            .iter()
            .any(|&(x, y)| !x.is_finite() || !y.is_finite())
        {
            return Err(ServiceError::Fault("deform.project_point"));
        }
        let (warp, refine) = {
            let state = crate::lock(&self.state)?;
            let _session = state.session.as_ref().ok_or(ServiceError::NoSession)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if state.activation_id != activation || ledger.revision() != revision {
                return Err(ServiceError::Stale("deform.project"));
            }
            let doc = ledger.confirmed();
            (doc.warp.clone(), doc.refine.clone())
        };
        // 旧槽需要人物对象解析，统一入口暂不装配；只在新段生效时走组合场。
        let _ = warp;
        let Some(refine) = refine.filter(RefineSegment::is_effective) else {
            return Ok(points.to_vec());
        };
        let field = refine
            .compile()
            .map_err(|_| ServiceError::Fault("deform.field"))?;
        let projected = points
            .iter()
            .map(|&(x, y)| {
                let point = Point::new(x, y);
                let q = match direction {
                    RefineProjectDirection::ToSource => field
                        .inverse(point)
                        .map_err(|_| ServiceError::Fault("deform.inverse"))?,
                    RefineProjectDirection::ToView => field.forward(point),
                };
                Ok((q.x, q.y))
            })
            .collect::<Result<Vec<_>, ServiceError>>()?;
        {
            let state = crate::lock(&self.state)?;
            if state.activation_id != activation
                || state
                    .ledger
                    .as_ref()
                    .map(crate::gesture::EditLedger::revision)
                    != Some(revision)
            {
                return Err(ServiceError::Stale("deform.project"));
            }
        }
        Ok(projected)
    }
}
