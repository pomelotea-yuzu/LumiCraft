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

use crate::culling::analyze::{
    AnalysisMember, MemberEyes, RuleSet, analyze_group_with, member_eyes_from_vision,
};
use crate::culling::eyes::VisionEyeProvider;
use crate::culling::flow::CheckCancel;
use crate::culling::proxy::proxy_from_srgb8;
use crate::culling::source::{SourceTicket, classify_ticket};
use crate::culling::state::{
    CullingAccepted, CullingIntent, CullingPage, CullingStatus, CullingView, FrozenGroup, IntentId,
    ItemWire, RunId,
};
use crate::culling::{CheckOptions, Proxy};
use crate::error::ServiceError;
use crate::lock;
use crate::{EditorService, TaskClass, TaskPriority};

use crate::archive::SourceBinding;
use crate::verify::{Verification, verify_source_with_bytes};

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
        let group = {
            let state = lock(&self.state)?;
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
        // V3-13/3.4：未选闭眼时不请求 Vision；选中但供应者不可用时只停闭眼项。
        let eye_available = checks.closed_eyes && VisionEyeProvider::available();
        let still_current = || !cancel.is_cancelled();
        // V3-13/3.2：重试只补失败项，其余复用上轮有效特征，不重复读盘/解码。
        let reuse = if retry_failed {
            self.culling.lock().map_or_else(
                |_| std::collections::HashMap::default(),
                |rt| rt.snapshot_reuse(),
            )
        } else {
            std::collections::HashMap::default()
        };

        // C32：分析类工作位准入。demand 不预留字节：源/代理/解码按既有分项计费。
        let admit_key = format!("culling:{run_id}");
        let permit = match self.admit_task(
            TaskClass::Analysis,
            admit_key,
            Vec::new(),
            TaskPriority::Normal,
            Duration::from_secs(3),
        ) {
            Ok(p) => p,
            Err(_error) => {
                let _ = self.culling.lock().map(|mut rt| {
                    rt.progress(run_id, "cancelled", 0, total);
                });
                return;
            }
        };

        // 逐张读取、解码、分析。取消在入队前与每张开始前查（握手点）。
        let mut members: Vec<AnalysisMember> = Vec::with_capacity(group.photo_ids.len());
        let mut eyes: Vec<MemberEyes> = Vec::with_capacity(group.photo_ids.len());
        let max_bytes = self.budget.config().max_source_bytes;
        let limits = crate::culling_limits(self.budget.config());

        if still_current() {
            for (index, photo_id) in group.photo_ids.iter().enumerate() {
                if !still_current() {
                    break;
                }
                // V3-13/3.2：重试时成功项直接复用缓存，不重读盘也不重新请求 Vision。
                if retry_failed && let Some((cached_member, cached_eyes)) = reuse.get(photo_id) {
                    let one = crate::culling::analyze::analyze_member(
                        cached_member,
                        cached_eyes,
                        RuleSet::default(),
                        checks,
                    );
                    if still_current() {
                        let _ = self.culling.lock().map(|mut rt| {
                            rt.settle_incremental(run_id, one);
                        });
                    }
                    members.push(cached_member.clone());
                    eyes.push(cached_eyes.clone());
                    let _ = self.culling.lock().map(|mut rt| {
                        rt.progress(run_id, "reading", index as u32 + 1, total);
                    });
                    continue;
                }
                let outcome =
                    self.read_one_for_culling(photo_id, max_bytes, &limits, &still_current);
                if let Ok((srgb, _ticket, capture_time, device)) = outcome {
                    let proxy = proxy_from_srgb8(&srgb);
                    // 眼部观测：能力不可用只停该项。
                    let member_eyes = if eye_available {
                        let p = crate::culling::Proxy {
                            width: proxy.width,
                            height: proxy.height,
                            rgba: proxy.rgba.clone(),
                        };
                        match VisionEyeProvider.observe_faces(&p) {
                            Ok(v) => member_eyes_from_vision(v),
                            Err(_) => MemberEyes {
                                raw_face_count: 0,
                                face_confidence: 0.0,
                                left: None,
                                right: None,
                                faces: Vec::new(),
                                unavailable: Some("culling.eye.observe_failed"),
                            },
                        }
                    } else {
                        MemberEyes {
                            raw_face_count: 0,
                            face_confidence: 0.0,
                            left: None,
                            right: None,
                            faces: Vec::new(),
                            unavailable: Some("culling.eye.unavailable"),
                        }
                    };
                    // 源票已在读取时收敛（未核验项不为它建基准）。
                    let member = AnalysisMember {
                        photo_id: photo_id.clone(),
                        proxy,
                        capture_time,
                        device,
                    };
                    // V3-13/3.1：逐张读取后立即判定 blur/过曝/闭眼并增量发布，
                    // 相似建议待特征齐全后在匹配阶段补齐。迟到 run 不写入。
                    let one = crate::culling::analyze::analyze_member(
                        &member,
                        &member_eyes,
                        RuleSet::default(),
                        checks,
                    );
                    if still_current() {
                        let _ = self.culling.lock().map(|mut rt| {
                            rt.settle_incremental(run_id, one);
                        });
                    }
                    members.push(member);
                    eyes.push(member_eyes);
                } else {
                    // 单项读失败不影响其余项：留一个空成员占位，状态标 failed。
                    members.push(AnalysisMember {
                        photo_id: photo_id.clone(),
                        proxy: Proxy {
                            width: 1,
                            height: 1,
                            rgba: vec![0, 0, 0, 0],
                        },
                        capture_time: None,
                        device: None,
                    });
                    eyes.push(MemberEyes {
                        raw_face_count: 0,
                        face_confidence: 0.0,
                        left: None,
                        right: None,
                        faces: Vec::new(),
                        unavailable: Some("source.read_failed"),
                    });
                }
                let _ = self.culling.lock().map(|mut rt| {
                    rt.progress(run_id, "reading", index as u32 + 1, total);
                });
            }
        }

        // 规则分析（含相似配对），取消在每个成员开始前查。
        let is_cancelled = || cancel.is_cancelled();
        let items: Vec<ItemWire> =
            analyze_group_with(&members, &eyes, RuleSet::default(), checks, &is_cancelled);
        // 读取失败项覆盖为 failed（只影响该项）。
        let items: Vec<ItemWire> = items
            .into_iter()
            .enumerate()
            .map(|(i, mut w)| {
                if eyes[i].unavailable == Some("source.read_failed") {
                    w.states = vec![("all".to_string(), "failed".to_string())];
                    w.suggestions.clear();
                }
                w
            })
            .collect();

        if let Ok(mut rt) = self.culling.lock()
            && still_current()
        {
            // V3-13/3.2：先存成功项特征，再落定结果（settle 会消费 items）。
            rt.store_reuse(&members, &eyes, &items);
            rt.settle(run_id, items);
        }
        // 不 finish：落定的 run 仍须能被 status/view/page 查询；显式停止、
        // 重查或换组才撤销它。取消信号保留作握手点，工作位 Permit 在此释放。
        drop(permit);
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

    /// 读一名成员并生成 SDR 成品与拍摄元数据；返回源票供调用方决定是否建立 C28 基准。
    /// V3-13/2.2：核验与解码消费同一份缓冲，不再按路径重开。
    #[allow(clippy::too_many_arguments)]
    fn read_one_for_culling(
        &self,
        photo_id: &str,
        max_bytes: u64,
        limits: &lumicraft_io::Limits,
        still_current: &impl Fn() -> bool,
    ) -> Result<
        (
            lumicraft_io::Srgb8,
            SourceTicket,
            Option<String>,
            Option<String>,
        ),
        ServiceError,
    > {
        let (path, ticket, expected) = {
            let state = lock(&self.state)?;
            let ws = state
                .workspace
                .as_ref()
                .ok_or(ServiceError::Fault("workspace.none"))?;
            let entry = ws
                .find(photo_id)
                .ok_or(ServiceError::Fault("workspace.photo"))?;
            let ticket = classify_ticket(entry);
            let expected = entry
                .expected_binding
                .clone()
                .or_else(|| entry.verified_binding.clone());
            (entry.path.clone(), ticket, expected)
        };
        // 项目未核验占位不建立 C28 基准：不读、不发布该项建议。
        if ticket == SourceTicket::ProjectUnverified {
            return Err(ServiceError::Fault("culling.source.unverified"));
        }
        let root = {
            let state = lock(&self.state)?;
            state.workspace.as_ref().and_then(|ws| ws.root_path.clone())
        };
        let (verification, raw_bytes) = verify_source_with_bytes(
            &path,
            root.as_deref(),
            expected.as_ref(),
            max_bytes,
            still_current,
        );
        let binding: SourceBinding = match verification {
            Verification::Verified(b) | Verification::Unverified(b) => b,
            Verification::Missing => return Err(ServiceError::Fault("source.missing")),
            Verification::Mismatch => return Err(ServiceError::Stale("source.mismatch")),
            Verification::Retryable(e) => return Err(e),
        };
        // 源票严格性：有预期的成员必须核对同一份绑定，不因同路径换字节而降级。
        if ticket.requires_expected()
            && expected
                .as_ref()
                .is_some_and(|e| e.sha256 != binding.sha256)
        {
            return Err(ServiceError::Stale("source.mismatch"));
        }
        // V3-13/2.2：同一缓冲既做 EXIF 探测也做解码，绝不按路径重开。
        let meta = lumicraft_io::probe(&raw_bytes).meta;
        let capture_time = meta.as_ref().and_then(|m| m.date_time_original.clone());
        let device = meta.as_ref().and_then(|m| {
            m.body_serial
                .clone()
                .or_else(|| match (m.make.as_deref(), m.model.as_deref()) {
                    (Some(make), Some(model)) => Some(format!("{make} {model}")),
                    (Some(make), None) => Some(make.to_string()),
                    (None, Some(model)) => Some(model.to_string()),
                    _ => None,
                })
        });
        let input = lumicraft_io::ReadOnlyInput::from_digest(raw_bytes, &binding.sha256)
            .map_err(ServiceError::Io)?;
        let verified = lumicraft_io::VerifiedBytes::establish(input);
        let source = lumicraft_io::inspect(&verified, limits).map_err(ServiceError::Io)?;
        let exposure = lumicraft_io::exposure_plan(&source, 0.0).map_err(ServiceError::Io)?;
        let axes = lumicraft_io::RawAxes {
            temperature_offset: 0.0,
            tint_offset: 0.0,
            develop: None,
        };
        let working = lumicraft_io::working_with_axes(&source, &verified, limits, &exposure, axes)
            .map_err(ServiceError::Io)?;
        let srgb = lumicraft_io::to_srgb8(&working, AlphaHandling::FlattenOnLinearWhite);
        Ok((srgb, ticket, capture_time, device))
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
