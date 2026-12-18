//! C28 · 辅助选片的服务编排（FIX04 边界：只经只读投影读工作区）。
//!
//! 命令层先把 `workspaceId + bindingGeneration` 与递增意图号交给这里；本模块冻结组
//! 范围、经 C32 `Analysis` 工作位逐张读取未编辑原片→中性显影→代理→规则，落定结果。
//! 全程不写编辑文档、项目、星标或导出清单；读文件只走 `verify_source` 的单句柄、
//! 限长、可取消接缝，退出工作位才归还租约。

#![allow(
    clippy::cast_possible_truncation,
    clippy::doc_markdown,
    reason = "组计数换算与协议文档"
)]
use std::sync::Arc;
use std::time::Duration;

use lumicraft_io::AlphaHandling;

use crate::budget::BudgetKind;
use crate::culling::CheckOptions;
use crate::culling::analyze::{
    AnalysisMember, MemberEyes, RuleSet, analyze_member, member_eyes_from_vision,
};
use crate::culling::eyes::VisionEyeProvider;
use crate::culling::flow::{CheckCancel, CheckedPhoto};
use crate::culling::proxy::proxy_from_srgb8;
use crate::culling::rules::{match_similarities, similarity_feature_with_meta};
use crate::culling::source::{SourceTicket, classify_ticket};
use crate::culling::state::{
    CullingAccepted, CullingIntent, CullingPage, CullingStatus, CullingView, FrozenGroup, IntentId,
    ItemWire, RunId,
};
use crate::error::ServiceError;
use crate::lock;
use crate::{EditorService, TaskClass, TaskPriority};
use std::collections::HashMap;

use crate::archive::SourceBinding;
use crate::verify::{Verification, verify_source, verify_source_with_bytes};

/// start 请求（命令层传入；不含路径与成员列表）。
#[derive(Debug, Clone)]
pub struct CullingStart {
    pub workspace_id: String,
    pub binding_generation: u64,
    pub intent: IntentId,
    pub refresh: bool,
    /// V3-13/2.1：按当前查询的有序成员 ID 冻结范围。空表示沿用整个工作区（旧入口兼容）。
    /// 服务按工作区清单过滤、去重、保序，拒绝不属于本工作区的 ID。
    pub member_ids: Vec<String>,
    /// V3-13/3.4：本次要检查的项目开关；全关时拒绝启动。
    pub checks: CheckOptions,
    /// V3-13/3.2：只补失败项并复用上轮成功项特征；false 为全量检查。
    pub retry_failed: bool,
}

impl EditorService {
    /// 分配一个作用域明确的意图号（invoke 之前调用，回票前即可撤销）。
    #[must_use]
    pub fn culling_alloc_intent(&self) -> IntentId {
        match self.culling.lock() {
            Ok(mut rt) => rt.alloc_intent(),
            Err(_) => 0,
        }
    }

    /// 只读小摘要轮询（不打开投影门、不重扫磁盘）。
    #[must_use]
    pub fn culling_status(&self) -> Option<CullingStatus> {
        self.culling.lock().ok()?.status()
    }

    /// 按原意图停止（回票前也可撤销）。
    #[must_use]
    pub fn culling_stop(&self, intent: IntentId) -> bool {
        match self.culling.lock() {
            Ok(mut rt) => rt.stop(intent),
            Err(_) => false,
        }
    }

    /// 冻结当前工作区范围并登记一次检查，**立即回票**：读取/等额度/显影/复验全部
    /// 由 [`Self::culling_execute`] 在门外后台执行，状态与停止不等后台结果（D1）。
    ///
    /// 返回票、冻结范围与本次取消句柄；调用方把后两者交给 `culling_execute`。
    ///
    /// # Errors
    /// 无工作区、工作区/代次不符或意图已被撤销时返回稳定错误码。
    pub fn culling_accept(
        &self,
        req: &CullingStart,
    ) -> Result<(CullingAccepted, FrozenGroup, Arc<CheckCancel>), ServiceError> {
        // V3-13/3.4：没有任何启用项时不启动，避免空跑与误报"未发现"。
        if !req.checks.any() {
            return Err(ServiceError::Fault("culling.checks.empty"));
        }
        // 冻结范围：一次性从工作区取有序 photo_id 快照，之后切图/筛选/星标不改它。
        // V3-13/2.1：若给定 member_ids，按工作区清单过滤、去重、保序；跨来源/不存在的
        // ID 直接拒绝（不静默丢），空清单沿用整个工作区（旧入口兼容）。
        let state = lock(&self.state)?;
        let group = {
            let ws = state
                .workspace
                .as_ref()
                .ok_or(ServiceError::Fault("workspace.none"))?;
            if ws.id != req.workspace_id {
                return Err(ServiceError::Stale("workspace"));
            }
            if ws.binding_generation != req.binding_generation {
                return Err(ServiceError::Stale("workspace.binding"));
            }
            let known: std::collections::HashSet<&str> =
                ws.entries.iter().map(|e| e.photo_id.as_str()).collect();
            let photo_ids = if req.member_ids.is_empty() {
                ws.entries
                    .iter()
                    .map(|e| e.photo_id.clone())
                    .collect::<Vec<_>>()
            } else {
                let mut seen = std::collections::HashSet::new();
                let mut ids = Vec::with_capacity(req.member_ids.len());
                for id in &req.member_ids {
                    if !known.contains(id.as_str()) {
                        return Err(ServiceError::Stale("culling.member.foreign"));
                    }
                    if seen.insert(id.as_str()) {
                        ids.push(id.clone());
                    }
                }
                ids
            };
            FrozenGroup {
                workspace_id: ws.id.clone(),
                binding_generation: ws.binding_generation,
                photo_ids,
            }
        };
        if group.photo_ids.is_empty() {
            return Err(ServiceError::Fault("culling.scope.empty"));
        }
        let (accepted, cancel) = {
            let mut rt = lock(&self.culling)?;
            rt.accept(CullingIntent {
                intent: req.intent,
                group: group.clone(),
                refresh: req.refresh,
                checks: req.checks,
                retry_failed: req.retry_failed,
            })
            .ok_or(ServiceError::Stale("culling.intent"))?
        };
        Ok((accepted, group, cancel))
    }

    /// 后台执行已受理的检查：逐张读取/显影/观测→规则→落定。不持有服务状态锁或视图门。
    /// 取消信号在每个握手点查；迟到回包按原 run/版本接纳，不覆盖新状态。
    #[allow(
        clippy::too_many_lines,
        reason = "逐张读取/观测/规则/落定在同一函数内保持取消与租约顺序"
    )]
    pub fn culling_execute(
        &self,
        run_id: RunId,
        group: &FrozenGroup,
        cancel: &CheckCancel,
        checks: CheckOptions,
        retry_failed: bool,
    ) {
        let total = group.photo_ids.len() as u32;
        let eye_available = checks.closed_eyes && VisionEyeProvider::available();
        let current = || !cancel.is_cancelled();
        let mut items = Vec::with_capacity(group.photo_ids.len());
        let mut features = Vec::new();
        let mut bindings = HashMap::new();
        for (index, photo_id) in group.photo_ids.iter().enumerate() {
            if !current() {
                break;
            }
            let cached = retry_failed
                .then(|| self.culling.lock().ok()?.cached(photo_id))
                .flatten();
            let changed = cached.as_ref().is_some_and(|old| {
                !self.verify_culling_binding(group, photo_id, &old.binding, &current)
            });
            let cached = cached.filter(|old| {
                old.item
                    .states
                    .iter()
                    .all(|(_, state)| state != "unavailable")
            });
            let checked = if changed {
                Err(ServiceError::Stale("source.mismatch"))
            } else {
                cached.map_or_else(
                    || self.check_culling_photo(group, photo_id, checks, eye_available, &current),
                    Ok,
                )
            };
            if !current() {
                break;
            }
            let item = match checked {
                Ok(photo) => {
                    if let Some(feature) = &photo.feature {
                        features.push(feature.clone());
                    }
                    bindings.insert(photo_id.clone(), photo.binding.clone());
                    let item = photo.item.clone();
                    if let Ok(mut runtime) = self.culling.lock() {
                        runtime.remember(run_id, photo);
                    }
                    item
                }
                Err(error) => ItemWire {
                    photo_id: photo_id.clone(),
                    suggestions: Vec::new(),
                    states: vec![(error.stable_code(), "failed".into())],
                },
            };
            if let Ok(mut runtime) = self.culling.lock() {
                runtime.settle_incremental(run_id, item.clone());
                runtime.progress(run_id, "reading", index as u32 + 1, total);
            }
            items.push(item);
        }
        if checks.similar && current() {
            if let Ok(mut runtime) = self.culling.lock() {
                runtime.progress(run_id, "matching", total, total);
            }
            let excluded = self.culling_pair_keys(group, &bindings);
            let same_capture = |a: &str, b: &str| {
                excluded
                    .get(a)
                    .zip(excluded.get(b))
                    .is_some_and(|(a, b)| a == b)
            };
            let found = match_similarities(
                &features,
                RuleSet::default().similarity,
                &same_capture,
                &|| !current(),
            );
            let mut outcomes: HashMap<_, _> = features
                .into_iter()
                .zip(found)
                .map(|(f, candidates)| (f.photo_id, (f.informative, candidates)))
                .collect();
            for item in &mut items {
                if let Some((informative, candidates)) = outcomes.remove(&item.photo_id) {
                    if let Some((_, state)) =
                        item.states.iter_mut().find(|(kind, _)| kind == "similar")
                    {
                        *state = if informative {
                            "completed"
                        } else {
                            "undecidable"
                        }
                        .into();
                    }
                    item.suggestions
                        .extend(candidates.into_iter().map(Into::into));
                }
            }
        }
        if let Ok(mut runtime) = self.culling.lock() {
            if current() {
                runtime.settle(run_id, items);
            } else {
                runtime.cancelled(run_id);
            }
        }
    }

    fn check_culling_photo(
        &self,
        group: &FrozenGroup,
        photo_id: &str,
        checks: CheckOptions,
        eye_available: bool,
        current: &impl Fn() -> bool,
    ) -> Result<CheckedPhoto, ServiceError> {
        let _permit = self.admit_task(
            TaskClass::Analysis,
            format!("culling:{photo_id}"),
            Vec::new(),
            TaskPriority::Normal,
            Duration::from_secs(3),
        )?;
        if !current() {
            return Err(ServiceError::Cancelled("culling"));
        }
        let (proxy, binding, capture_time, device) =
            self.read_culling_proxy(group, photo_id, current)?;
        let _proxy = self
            .budget
            .try_acquire(BudgetKind::External, proxy.rgba.len() as u64)?;
        let eye = if eye_available {
            VisionEyeProvider
                .observe_faces(&proxy)
                .ok()
                .map(member_eyes_from_vision)
        } else {
            None
        }
        .unwrap_or(MemberEyes {
            raw_face_count: 0,
            face_confidence: 0.0,
            left: None,
            right: None,
            faces: Vec::new(),
            unavailable: Some("culling.eye.unavailable"),
        });
        let feature = checks
            .similar
            .then(|| similarity_feature_with_meta(photo_id, &proxy, capture_time, device));
        let member = AnalysisMember {
            photo_id: photo_id.to_string(),
            proxy,
            capture_time: None,
            device: None,
        };
        Ok(CheckedPhoto {
            item: analyze_member(&member, &eye, RuleSet::default(), checks),
            feature,
            binding,
        })
    }

    fn culling_pair_keys(
        &self,
        group: &FrozenGroup,
        bindings: &HashMap<String, SourceBinding>,
    ) -> HashMap<String, String> {
        let Some(archive) = self.archive_handle() else {
            return HashMap::new();
        };
        let mut pairs = HashMap::new();
        for (id, binding) in bindings {
            if let Ok(Some(pair)) = archive.load_pair_by_sha(&binding.sha256)
                && (&pair.raw == binding || &pair.jpeg == binding)
            {
                pairs.insert(id.clone(), pair.pair_id);
            }
        }
        if let Ok(suggestions) = self.browse_pair_suggestions(&group.workspace_id)
            && let Some(suggestions) = suggestions["pairs"].as_array()
        {
            for pair in suggestions {
                let Some(raw) = pair["rawId"].as_str() else {
                    continue;
                };
                let Some(jpeg) = pair["jpegId"].as_str() else {
                    continue;
                };
                if !pairs.contains_key(raw)
                    && !pairs.contains_key(jpeg)
                    && let Some((raw_binding, jpeg_binding)) =
                        bindings.get(raw).zip(bindings.get(jpeg))
                    && matches!(
                        archive.is_pair_excluded(&raw_binding.sha256, &jpeg_binding.sha256),
                        Ok(false)
                    )
                {
                    pairs.insert(raw.to_string(), format!("suggested:{raw}"));
                    pairs.insert(jpeg.to_string(), format!("suggested:{raw}"));
                }
            }
        }
        pairs
    }

    fn verify_culling_binding(
        &self,
        group: &FrozenGroup,
        photo_id: &str,
        expected: &SourceBinding,
        current: &impl Fn() -> bool,
    ) -> bool {
        let Ok((path, root, _, _)) = self.culling_source(group, photo_id) else {
            return false;
        };
        matches!(verify_source(&path, root.as_deref(), Some(expected), self.budget.config().max_source_bytes, current),
            Verification::Verified(ref binding) if binding == expected)
    }

    /// 同步便利封装：受理并就地执行完（供确定性测试与非 Tauri 调用方）。
    /// 桌面正式入口用 `culling_accept` + 后台 `culling_execute`，不阻塞回票。
    ///
    /// # Errors
    /// 同 [`Self::culling_accept`]：无工作区、代次不符或意图被撤销。
    pub fn culling_start(&self, req: &CullingStart) -> Result<CullingAccepted, ServiceError> {
        let (accepted, group, cancel) = self.culling_accept(req)?;
        if !accepted.already_running {
            self.culling_execute(
                accepted.run_id,
                &group,
                &cancel,
                accepted.checks,
                accepted.retry_failed,
            );
        }
        Ok(accepted)
    }

    #[allow(clippy::type_complexity)]
    fn culling_source(
        &self,
        group: &FrozenGroup,
        id: &str,
    ) -> Result<
        (
            std::path::PathBuf,
            Option<std::path::PathBuf>,
            SourceTicket,
            Option<SourceBinding>,
        ),
        ServiceError,
    > {
        let state = lock(&self.state)?;
        let ws = state
            .workspace
            .as_ref()
            .ok_or(ServiceError::Fault("workspace.none"))?;
        if ws.id != group.workspace_id || ws.binding_generation != group.binding_generation {
            return Err(ServiceError::Stale("workspace.binding"));
        }
        let entry = ws.find(id).ok_or(ServiceError::Fault("workspace.photo"))?;
        let ticket = classify_ticket(entry);
        if ticket == SourceTicket::ProjectUnverified {
            return Err(ServiceError::Fault("culling.source.unverified"));
        }
        Ok((
            entry.path.clone(),
            ws.root_path.clone(),
            ticket,
            entry
                .expected_binding
                .clone()
                .or_else(|| entry.verified_binding.clone()),
        ))
    }

    #[allow(clippy::type_complexity)]
    fn read_culling_proxy(
        &self,
        group: &FrozenGroup,
        photo_id: &str,
        current: &impl Fn() -> bool,
    ) -> Result<
        (
            crate::culling::Proxy,
            SourceBinding,
            Option<String>,
            Option<String>,
        ),
        ServiceError,
    > {
        let (verified, binding, _lease) =
            self.read_culling_bytes(group, photo_id, None, current)?;
        let meta = lumicraft_io::probe(verified.bytes()).meta;
        let capture_time = meta.as_ref().and_then(|m| m.date_time_original.clone());
        let device = meta.as_ref().and_then(|m| {
            m.body_serial.clone().or_else(|| {
                m.make
                    .as_ref()
                    .zip(m.model.as_ref())
                    .map(|(a, b)| format!("{a} {b}"))
            })
        });
        let (working, _work_lease) = self.culling_work(&verified, true)?;
        let srgb_size = u64::from(working.width()) * u64::from(working.height()) * 4;
        let _srgb = self.budget.try_acquire(BudgetKind::External, srgb_size)?;
        let srgb = lumicraft_io::to_srgb8(&working, AlphaHandling::Keep);
        Ok((proxy_from_srgb8(&srgb), binding, capture_time, device))
    }

    fn read_culling_bytes(
        &self,
        group: &FrozenGroup,
        photo_id: &str,
        seen: Option<&SourceBinding>,
        still_current: &impl Fn() -> bool,
    ) -> Result<
        (
            lumicraft_io::VerifiedBytes,
            SourceBinding,
            crate::budget::BudgetLease,
        ),
        ServiceError,
    > {
        let (path, root, ticket, expected) = self.culling_source(group, photo_id)?;
        let expected = seen.or(expected.as_ref());
        let length = std::fs::metadata(&path)
            .map_err(|_| ServiceError::Fault("source.missing"))?
            .len();
        let max_bytes = self.budget.config().max_source_bytes.min(length);
        let lease = self.budget.try_acquire(BudgetKind::Source, max_bytes)?;
        let (verification, raw_bytes) =
            verify_source_with_bytes(&path, root.as_deref(), expected, max_bytes, still_current);
        let binding: SourceBinding = match verification {
            Verification::Verified(b) | Verification::Unverified(b) => b,
            Verification::Missing => return Err(ServiceError::Fault("source.missing")),
            Verification::Mismatch => return Err(ServiceError::Stale("source.mismatch")),
            Verification::Retryable(e) => return Err(e),
        };
        // 源票严格性：有预期的成员必须核对同一份绑定，不因同路径换字节而降级。
        if ticket.requires_expected() && expected.is_some_and(|e| e.sha256 != binding.sha256) {
            return Err(ServiceError::Stale("source.mismatch"));
        }
        let input = lumicraft_io::ReadOnlyInput::from_digest(raw_bytes, &binding.sha256)
            .map_err(ServiceError::Io)?;
        Ok((
            lumicraft_io::VerifiedBytes::establish(input),
            binding,
            lease,
        ))
    }

    #[allow(
        clippy::used_underscore_binding,
        reason = "将缩放显影的现有工作图租约移交给复核调用方"
    )]
    fn culling_work(
        &self,
        bytes: &lumicraft_io::VerifiedBytes,
        reduced: bool,
    ) -> Result<
        (
            lumicraft_core::WorkingImage,
            Option<crate::budget::BudgetLease>,
        ),
        ServiceError,
    > {
        let limits = crate::culling_limits(self.budget.config());
        let source = lumicraft_io::inspect(bytes, &limits)?;
        if reduced && source.container.is_raw() {
            let edge = crate::culling::MAX_PROXY_EDGE;
            let snapshot = lumicraft_io::snapshot_with_document(
                &source,
                &lumicraft_core::EditDocument::baseline(),
                0,
            );
            let plan = lumicraft_core::RenderPlan::compile(
                &snapshot,
                lumicraft_core::RenderTarget::Fit {
                    width: edge,
                    height: edge,
                },
            )?;
            if let Some(scaled) = self.try_raw_fit_fast(&source, bytes, &plan)? {
                return Ok((scaled.image, scaled._lease));
            }
        }
        let peak = self.work_peak_bytes(&source)?;
        let _ = lock(&self.cache)?.reserve(peak);
        let lease = self.budget.try_acquire(BudgetKind::Work, peak)?;
        let exposure = lumicraft_io::exposure_plan(&source, 0.0)?;
        let working = lumicraft_io::working_with_axes(
            &source,
            bytes,
            &limits,
            &exposure,
            lumicraft_io::RawAxes::default(),
        )?;
        Ok((working, Some(lease)))
    }

    /// 原片复核只读取指定来源，并用已检查的身份核对同一份字节。
    ///
    /// # Errors
    /// 来源、结果或文件已变化，无法读取或工作预算不足。
    pub fn culling_review_frame(
        &self,
        workspace_id: &str,
        generation: u64,
        run_id: Option<RunId>,
        photo_id: &str,
        region: Option<[f64; 4]>,
    ) -> Result<(Vec<u8>, SourceBinding), ServiceError> {
        let group = FrozenGroup {
            workspace_id: workspace_id.to_string(),
            binding_generation: generation,
            photo_ids: Vec::new(),
        };
        let seen = if let Some(run_id) = run_id {
            let runtime = lock(&self.culling)?;
            if runtime.status().is_none_or(|s| s.run_id != run_id) {
                return Err(ServiceError::Stale("culling.review.run"));
            }
            Some(
                runtime
                    .cached(photo_id)
                    .ok_or(ServiceError::Stale("culling.review.photo"))?
                    .binding,
            )
        } else {
            None
        };
        let permit = self.admit_task(
            TaskClass::Interactive,
            format!("culling-review:{photo_id}"),
            Vec::new(),
            TaskPriority::Normal,
            Duration::from_secs(3),
        )?;
        let outcome = self.read_culling_bytes(&group, photo_id, seen.as_ref(), &|| true);
        let (verified, binding, _lease) = match outcome {
            Ok(value) => value,
            Err(error) => {
                if seen.is_some()
                    && matches!(
                        error,
                        ServiceError::Stale(_) | ServiceError::Fault("source.missing")
                    )
                    && let Ok(mut runtime) = self.culling.lock()
                    && runtime.status().is_some_and(|s| Some(s.run_id) == run_id)
                {
                    runtime.invalidate_member(photo_id);
                }
                return Err(error);
            }
        };
        let (working, _lease) = self.culling_work(&verified, region.is_none())?;
        let frame = self.culling_review_pixels(&working, region)?;
        let png = lumicraft_io::encode_png(&frame)?;
        let _ = self.culling_source(&group, photo_id)?;
        drop(permit);
        Ok((png, binding))
    }

    #[allow(clippy::cast_sign_loss)]
    fn culling_review_pixels(
        &self,
        working: &lumicraft_core::WorkingImage,
        region: Option<[f64; 4]>,
    ) -> Result<lumicraft_io::Srgb8, ServiceError> {
        let extent = (working.width(), working.height());
        let (x, y, w, h, width, height) = if let Some([cx, cy, w, h]) = region {
            if ![cx, cy, w, h].iter().all(|n| n.is_finite()) {
                return Err(ServiceError::Fault("culling.review.region"));
            }
            let w = (w.clamp(1.0, 1536.0) as u32).min(extent.0);
            let h = (h.clamp(1.0, 1536.0) as u32).min(extent.1);
            let x = ((cx.clamp(0.0, 1.0) * f64::from(extent.0)) as u32)
                .saturating_sub(w / 2)
                .min(extent.0 - w);
            let y = ((cy.clamp(0.0, 1.0) * f64::from(extent.1)) as u32)
                .saturating_sub(h / 2)
                .min(extent.1 - h);
            (x, y, w, h, w, h)
        } else {
            let (width, height) = crate::culling::proxy_extent(extent);
            (0, 0, extent.0, extent.1, width, height)
        };
        let bytes = crate::budget::ResourceBudget::estimate_work_bytes(width, height)?;
        let _lease = self.budget.try_acquire(BudgetKind::External, bytes)?;
        let mut frame = lumicraft_core::WorkingImage::zeros(width, height)
            .map_err(|_| ServiceError::Budget("culling.review.frame"))?;
        for row in 0..height {
            let sy = y + ((u64::from(row) * u64::from(h)) / u64::from(height)) as u32;
            for col in 0..width {
                let sx = x + ((u64::from(col) * u64::from(w)) / u64::from(width)) as u32;
                if let Some(pixel) = working.pixel(sx, sy) {
                    frame.set_pixel(col, row, pixel);
                }
            }
        }
        Ok(lumicraft_io::to_srgb8(&frame, AlphaHandling::Keep))
    }

    /// 恢复可见：先关投影门，登记一个待复验视图（权威版本从状态取）。
    #[must_use]
    pub fn culling_begin_view(&self, run_id: RunId) -> Option<CullingView> {
        self.culling.lock().ok()?.begin_view(run_id)
    }

    /// 复验回执：绑定视图与结果版本才打开投影门。
    #[must_use]
    pub fn culling_authorize_view(&self, view: &CullingView) -> bool {
        self.culling
            .lock()
            .is_ok_and(|mut rt| rt.authorize_view(view))
    }

    /// 按有效视图取一页（单在途）。
    #[must_use]
    pub fn culling_page(&self, view: &CullingView, page_size: usize) -> Option<CullingPage> {
        self.culling.lock().ok()?.take_page(view, page_size.min(32))
    }

    /// V3-13/3.3：按当前可见成员 ID 分批取页。只返回仍可见且有结果的成员。
    #[must_use]
    pub fn culling_page_visible(
        &self,
        view: &CullingView,
        visible_ids: &[String],
        offset: usize,
        page_size: usize,
    ) -> Option<CullingPage> {
        self.culling
            .lock()
            .ok()?
            .take_page_for_ids(view, visible_ids, offset, page_size.min(32))
    }

    /// Recheck the displayed source when the user explicitly restores a settled view.
    pub fn culling_revalidate_visible(&self, run_id: RunId, visible_ids: &[String]) -> bool {
        let Some(workspace) = self.workspace_snapshot() else {
            return false;
        };
        let group = FrozenGroup {
            workspace_id: workspace.id,
            binding_generation: workspace.binding_generation,
            photo_ids: Vec::new(),
        };
        for id in visible_ids {
            let seen = {
                let Ok(runtime) = self.culling.lock() else {
                    return false;
                };
                if runtime.status().is_none_or(|s| s.run_id != run_id) {
                    return false;
                }
                runtime.cached(id).map(|photo| photo.binding)
            };
            if let Some(binding) = seen
                && !self.verify_culling_binding(&group, id, &binding, &|| true)
                && let Ok(mut runtime) = self.culling.lock()
                && runtime.status().is_some_and(|s| s.run_id == run_id)
            {
                runtime.invalidate_member(id);
            }
        }
        true
    }

    /// 按原票 ACK 页租约。
    #[must_use]
    pub fn culling_ack_page(&self, token: u64) -> bool {
        self.culling.lock().is_ok_and(|mut rt| rt.ack_page(token))
    }

    /// 组级眼部能力（供 UI 显示不可用原因）。
    #[must_use]
    pub fn culling_capabilities(&self) -> serde_json::Value {
        serde_json::json!({
            "eyeAvailable": VisionEyeProvider::available(),
            "eyeProvider": VisionEyeProvider::version(),
            "rulesVersion": crate::culling::rules::RULES_VERSION,
            "inputVersion": crate::culling::rules::INPUT_VERSION,
        })
    }
}
