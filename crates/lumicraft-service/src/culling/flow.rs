//! C28 D1/D4/T05/T06 · 检查编排运行时（状态门 + 意图水位 + 取消信号）。
//!
//! `EditorService` 持一个 `CullingRuntime`：状态机负责票/视图/结果版本仲裁，取消信号
//! 是一个跨线程 `Arc<AtomicBool>`，供 C32 入队前与重工作前的握手。这里有界工作者在
//! 命令线程池里同步执行（person/depth 等分析同构），不在服务状态锁内做重工作。
//!
//! 业务编排（读文件、解码、跑规则）由调用方在拿到 `Arc<CheckCancel>` 后执行，
//! 每一步查 `still_current`，迟到回包按原意图/视图/版本接纳，不覆盖新状态。

#![allow(clippy::cast_possible_truncation, reason = "运行时计数换算")]
#![allow(clippy::cast_sign_loss, reason = "运行时计数换算")]
#![allow(clippy::cast_precision_loss, reason = "运行时计数换算")]
#![allow(clippy::cast_possible_wrap, reason = "运行时计数换算")]
#![allow(clippy::cast_lossless, reason = "运行时计数换算")]
#![allow(clippy::doc_markdown, reason = "运行时计数换算")]
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use std::collections::HashMap;

use super::analyze::{AnalysisMember, MemberEyes};
use super::eyes::VisionEyeProvider;
#[cfg(test)]
use super::rules::CheckOptions;
use super::state::{
    CullingAccepted, CullingIntent, CullingPage, CullingStateMachine, CullingStatus, CullingView,
    IntentId, RunId,
};

/// 跨线程取消信号：stop 改变它并唤醒同一 C32 队列（由调用方在握手点检查）。
#[derive(Debug)]
pub struct CheckCancel {
    flag: AtomicBool,
}

impl CheckCancel {
    #[must_use]
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            flag: AtomicBool::new(false),
        })
    }

    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::SeqCst)
    }

    pub fn cancel(&self) {
        self.flag.store(true, Ordering::SeqCst);
    }
}

/// C28 检查运行时：状态机 + 当前 run 的取消信号 + 最后授予的视图。
#[derive(Debug)]
pub struct CullingRuntime {
    machine: CullingStateMachine,
    cancel: Arc<CheckCancel>,
    /// 当前活动 run 的取消句柄（start 时替换）。
    active_cancel: Option<Arc<CheckCancel>>,
    /// 已登记、等待复验打开的视图（key=view_epoch）。
    pending_views: Vec<CullingView>,
    /// 是否已有眼部能力（组级不可用原因在 status 里体现）。
    eye_available: bool,
    /// V3-13/3.2：上一轮成功成员的代理与眼部观测，供精细重试复用，不重复解码。
    /// 只在同工作区、同检查项下复用；换组/换项清空。
    reuse: HashMap<String, (AnalysisMember, MemberEyes)>,
}

impl Default for CullingRuntime {
    fn default() -> Self {
        Self {
            machine: CullingStateMachine::default(),
            cancel: CheckCancel::new(),
            active_cancel: None,
            pending_views: Vec::new(),
            eye_available: VisionEyeProvider::available(),
            reuse: HashMap::new(),
        }
    }
}

impl CullingRuntime {
    /// WebView 在 invoke 前分配意图号。
    #[must_use]
    pub fn alloc_intent(&mut self) -> IntentId {
        self.machine.alloc_intent()
    }

    /// 接受一个启动/重查意图并冻结范围；返回票与本次 run 的取消句柄。
    pub fn accept(&mut self, intent: CullingIntent) -> Option<(CullingAccepted, Arc<CheckCancel>)> {
        let retry_failed = intent.retry_failed;
        let accepted = self.machine.accept(intent)?;
        // V3-13/3.2：非重试的新一轮清空复用缓存；重试保留上轮成功项特征。
        if !accepted.already_running && !retry_failed {
            self.reuse.clear();
        }
        let cancel = if accepted.already_running {
            Arc::clone(self.active_cancel.as_ref().unwrap_or(&self.cancel))
        } else {
            let c = CheckCancel::new();
            self.active_cancel = Some(Arc::clone(&c));
            self.pending_views.clear();
            c
        };
        Some((accepted, cancel))
    }

    /// V3-13/3.2：取上轮成功项的特征快照供重试复用（按 photo_id 索引）。
    #[must_use]
    pub fn snapshot_reuse(&self) -> HashMap<String, (AnalysisMember, MemberEyes)> {
        self.reuse.clone()
    }

    /// V3-13/3.2：保存本轮成功项的特征供后续重试复用；失败项不入缓存。
    pub fn store_reuse(
        &mut self,
        members: &[AnalysisMember],
        eyes: &[MemberEyes],
        items: &[super::state::ItemWire],
    ) {
        let mut next = HashMap::new();
        for ((member, eye), item) in members.iter().zip(eyes.iter()).zip(items.iter()) {
            let ok = item.states.iter().all(|(_, s)| s != "failed");
            if ok {
                next.insert(member.photo_id.clone(), (member.clone(), eye.clone()));
            }
        }
        self.reuse = next;
    }

    /// 按原意图停止：推进状态机水位并置位取消信号（不泛指当前 run）。
    pub fn stop(&mut self, intent: IntentId) -> bool {
        let changed = self.machine.cancel(intent);
        if changed && let Some(c) = self.active_cancel.as_ref() {
            c.cancel();
        }
        changed
    }

    /// 更新小摘要（只有当前 run 生效）。
    pub fn progress(
        &mut self,
        run_id: RunId,
        phase: &'static str,
        checked: u32,
        total: u32,
    ) -> bool {
        let unavailable = if self.eye_available {
            Vec::new()
        } else {
            vec!["closed_eyes.provider_unavailable"]
        };
        self.machine
            .update_progress(run_id, phase, checked, total, unavailable)
    }

    /// 落定结果（只有当前 run 生效）。
    pub fn settle(&mut self, run_id: RunId, items: Vec<super::state::ItemWire>) -> bool {
        self.machine.settle(run_id, items)
    }

    /// V3-13/3.1：增量落定单张有效结果。
    pub fn settle_incremental(&mut self, run_id: RunId, item: super::state::ItemWire) -> bool {
        self.machine.settle_incremental(run_id, item)
    }

    /// 成员失效：撤成员及所有以它为对端的建议。
    pub fn invalidate_member(&mut self, photo_id: &str) -> bool {
        self.machine.invalidate_member(photo_id)
    }

    /// 小摘要轮询。
    #[must_use]
    pub fn status(&self) -> Option<CullingStatus> {
        self.machine.status()
    }

    /// 一次可见性登记：先关投影门，返回待复验的视图（含权威结果版本）。
    pub fn begin_view(&mut self, run_id: RunId) -> Option<CullingView> {
        let view = self.machine.begin_view(run_id)?;
        self.pending_views
            .retain(|v| v.view_epoch != view.view_epoch);
        self.pending_views.push(view.clone());
        Some(view)
    }

    /// 复验回执：绑定视图与结果版本，按当前权威状态打开投影门。
    #[allow(clippy::too_many_arguments)]
    pub fn authorize_view(&mut self, view: &CullingView) -> bool {
        let current = self.machine.status().map_or(0, |s| s.result_revision);
        let ok = self.machine.authorize_view(view, current);
        if ok {
            self.pending_views
                .retain(|v| v.view_epoch != view.view_epoch);
        }
        ok
    }

    /// 取一页（分页、单在途、ACK 归还）。
    pub fn take_page(&mut self, view: &CullingView, page_size: usize) -> Option<CullingPage> {
        self.machine.take_page(view, page_size)
    }

    /// V3-13/3.3：按可见成员 ID 分批取页。
    pub fn take_page_for_ids(
        &mut self,
        view: &CullingView,
        ids: &[String],
        offset: usize,
        page_size: usize,
    ) -> Option<CullingPage> {
        self.machine.take_page_for_ids(view, ids, offset, page_size)
    }

    /// ACK 页租约。
    pub fn ack_page(&mut self, token: u64) -> bool {
        self.machine.ack_page(token)
    }

    /// run 完成，清空活动 run（终态）。
    pub fn finish(&mut self, run_id: RunId) -> bool {
        let ok = self.machine.finish(run_id);
        if ok {
            self.active_cancel = None;
            self.pending_views.clear();
        }
        ok
    }

    /// V3-13/R1：同来源进修图只收起展示，不撤销活动轮、结果版本或取消水位。
    /// 关闭投影门与在途页，返回时前端需重新 begin_view 复验。
    pub fn suspend_for_display(&mut self) {
        self.machine.suspend_display();
        self.pending_views.clear();
    }

    /// 工作区更换整体失效。
    pub fn reset_workspace(&mut self) {
        self.machine.reset_workspace();
        self.active_cancel = None;
        self.pending_views.clear();
    }

    /// 当前 run 是否仍持有发布/写入资格。
    #[must_use]
    pub fn run_is_current(&self, run_id: RunId) -> bool {
        self.machine.run_is_current(run_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::culling::state::{FrozenGroup, ItemWire};

    fn group() -> FrozenGroup {
        FrozenGroup {
            workspace_id: "w1".into(),
            binding_generation: 1,
            photo_ids: vec!["a".into(), "b".into()],
        }
    }

    #[test]
    fn stop_signal_is_observable_before_and_after_accept() {
        let mut rt = CullingRuntime::default();
        let i = rt.alloc_intent();
        // 回票前撤销：意图被水位挡住，不启动。
        assert!(rt.stop(i));
        assert!(
            rt.accept(CullingIntent {
                intent: i,
                group: group(),
                refresh: false,
                checks: CheckOptions::default(),
                retry_failed: false,
            })
            .is_none()
        );
        // 新意图可启动，取消句柄可见。
        let i2 = rt.alloc_intent();
        let (accepted, cancel) = rt
            .accept(CullingIntent {
                intent: i2,
                group: group(),
                refresh: false,
                checks: CheckOptions::default(),
                retry_failed: false,
            })
            .unwrap();
        assert!(!cancel.is_cancelled());
        assert!(rt.stop(i2));
        assert!(cancel.is_cancelled());
        assert!(!rt.run_is_current(accepted.run_id));
    }

    #[test]
    fn view_authorization_uses_authoritative_revision() {
        let mut rt = CullingRuntime::default();
        let i = rt.alloc_intent();
        let (a, _) = rt
            .accept(CullingIntent {
                intent: i,
                group: group(),
                refresh: false,
                checks: CheckOptions::default(),
                retry_failed: false,
            })
            .unwrap();
        rt.progress(a.run_id, "reading", 1, 2);
        rt.settle(
            a.run_id,
            vec![
                ItemWire {
                    photo_id: "a".into(),
                    suggestions: vec![],
                    states: vec![],
                },
                ItemWire {
                    photo_id: "b".into(),
                    suggestions: vec![],
                    states: vec![],
                },
            ],
        );
        let v = rt.begin_view(a.run_id).unwrap();
        // 复验按权威版本打开门。
        assert!(rt.authorize_view(&v));
        let page = rt.take_page(&v, 1).unwrap();
        assert_eq!(page.items.len(), 1);
        // 失效后旧视图不能取页。
        rt.invalidate_member("b");
        assert!(rt.take_page(&v, 1).is_none());
    }

    #[test]
    fn reuse_cache_keeps_only_success_and_is_cleared_without_retry() {
        // V3-13/3.2：只缓存成功项；重试保留，普通新一轮清空。
        use super::super::analyze::AnalysisMember;
        use super::super::rules::Proxy;
        use crate::culling::state::ItemWire;
        let mut rt = CullingRuntime::default();
        let member = |id: &str| AnalysisMember {
            photo_id: id.into(),
            proxy: Proxy {
                width: 1,
                height: 1,
                rgba: vec![0, 0, 0, 0],
            },
            capture_time: None,
            device: None,
        };
        let no_eyes = || MemberEyes {
            raw_face_count: 0,
            face_confidence: 0.0,
            left: None,
            right: None,
            faces: Vec::new(),
            unavailable: Some("culling.eye.unavailable"),
        };
        let members = vec![member("a"), member("b")];
        let eyes = vec![no_eyes(), no_eyes()];
        let items = vec![
            ItemWire {
                photo_id: "a".into(),
                suggestions: vec![],
                states: vec![("all".into(), "completed".into())],
            },
            ItemWire {
                photo_id: "b".into(),
                suggestions: vec![],
                states: vec![("all".into(), "failed".into())],
            },
        ];
        rt.store_reuse(&members, &eyes, &items);
        let snap = rt.snapshot_reuse();
        assert!(snap.contains_key("a"), "成功项被缓存");
        assert!(!snap.contains_key("b"), "失败项不入缓存");

        // retry 意图保留缓存。
        let i = rt.alloc_intent();
        let _ = rt
            .accept(CullingIntent {
                intent: i,
                group: group(),
                refresh: true,
                checks: CheckOptions::default(),
                retry_failed: true,
            })
            .unwrap();
        assert!(rt.snapshot_reuse().contains_key("a"));
        // 非 retry 新一轮清空。
        let i2 = rt.alloc_intent();
        let _ = rt
            .accept(CullingIntent {
                intent: i2,
                group: group(),
                refresh: false,
                checks: CheckOptions::default(),
                retry_failed: false,
            })
            .unwrap();
        assert!(rt.snapshot_reuse().is_empty());
    }
}
