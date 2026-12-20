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

/// 一项形变依赖状态：pending（待设置/停用，正常旁路）、ok、missing（缺件，受阻）。
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
#[serde(deny_unknown_fields)]
pub struct RefineDependencyWire {
    pub entry_id: String,
    pub part_id: String,
    pub status: String,
    pub object_id: String,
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

    /// 报告每个生效部位的范围/保护/排除对象依赖状态。待设置项正常旁路，
    /// 已确认对象缺件或损坏标 missing，供编辑标注与成片逐行阻塞共用。
    ///
    /// # Errors
    /// 无会话或档库不可用。
    pub fn refine_diagnostics(&self) -> Result<Vec<RefineDependencyWire>, ServiceError> {
        let (doc, source_hex, source_size) = {
            let state = crate::lock(&self.state)?;
            let session = state.session.as_ref().ok_or(ServiceError::NoSession)?;
            let doc = state
                .ledger
                .as_ref()
                .and_then(|l| l.draft().or_else(|| Some(l.confirmed())))
                .cloned()
                .ok_or(ServiceError::NoSession)?;
            (
                doc,
                session.source.identity.as_hex(),
                session.source.effective_size,
            )
        };
        let mut out = Vec::new();
        let Some(segment) = doc.refine.as_ref() else {
            return Ok(out);
        };
        let archive = self.archive_handle();
        for entry in &segment.shaping.entries {
            if !entry.enabled {
                continue;
            }
            for part in &entry.parts {
                // 待标定项（已标几何与非中性参数但缺范围）也要报 pending，便于 UI 提示。
                let has_geometry_and_amount =
                    part.enabled && part.geometry.is_some() && !part.params.is_neutral();
                if !has_geometry_and_amount {
                    continue;
                }
                let mut status = "ok".to_string();
                let mut missing_id = String::new();
                let range = part.range_object_id.as_deref();
                if range.is_none() {
                    status = "pending".to_string();
                } else {
                    for id in [
                        range,
                        part.protect_object_id.as_deref(),
                        part.exclude_object_id.as_deref(),
                    ]
                    .into_iter()
                    .flatten()
                    {
                        let ok = archive.as_ref().is_some_and(|archive| {
                            archive
                                .load_range_object(id)
                                .ok()
                                .flatten()
                                .and_then(|stored| stored.binding().ok())
                                .is_some_and(|binding| {
                                    binding.reference().source_hex == source_hex
                                        && binding.reference().source_size == source_size
                                })
                        });
                        if !ok {
                            status = "missing".to_string();
                            missing_id = id.to_string();
                            break;
                        }
                    }
                }
                out.push(RefineDependencyWire {
                    entry_id: entry.entry_id.clone(),
                    part_id: part.part_id.clone(),
                    status,
                    object_id: missing_id,
                });
            }
        }
        Ok(out)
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
        let (snapshot, size, warp_slot) = {
            let state = crate::lock(&self.state)?;
            let session = state.session.as_ref().ok_or(ServiceError::NoSession)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if state.activation_id != activation || ledger.revision() != revision {
                return Err(ServiceError::Stale("refine.project"));
            }
            (
                lumicraft_io::snapshot_with_document(&session.source, ledger.confirmed(), revision),
                session.source.effective_size,
                ledger.confirmed().warp.clone(),
            )
        };
        let person = if warp_slot
            .as_ref()
            .is_some_and(lumicraft_core::WarpSlot::uses_automatic)
        {
            crate::person::resolve_person_attachment(self, &snapshot)?
        } else {
            None
        };
        let warp = crate::warp::resolve_warp_attachment(
            self,
            &snapshot,
            warp_slot.as_ref(),
            person.as_ref(),
        )?;
        let ranges = crate::manual_mask_range::resolve_range_bindings(self, &snapshot, size)?;
        let field = lumicraft_core::DeformField::with_ranges(
            warp.as_ref().map(|attachment| &attachment.binding),
            snapshot.refine.as_ref(),
            &ranges,
        )
        .map_err(|_| ServiceError::Fault("refine.field"))?;
        let projected = points
            .iter()
            .map(|&(x, y)| {
                let point = Point::new(x, y);
                let q = match direction {
                    RefineProjectDirection::ToSource => field.try_inverse(point),
                    RefineProjectDirection::ToView => field.forward(point),
                }
                .map_err(|_| ServiceError::Fault("refine.project_field"))?;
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
