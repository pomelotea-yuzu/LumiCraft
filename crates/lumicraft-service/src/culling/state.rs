//! C28 D1/D2 · 只读检查状态与结果接纳（权威状态门）。
//!
//! 关键不变量：
//! - 每次 start/重查在 invoke 之前分配作用域明确的单调意图号；回票前即可按原意图撤销。
//! - stop 指向原意图而非"当前 run"，可在收到 runId 前撤销；撤销记水位，旧 Start 晚到无效。
//! - 服务只有一个活动 run，由一个驱动消费；重查换 runId、撤掉旧票资格。
//! - 权威快照按 `result_revision` 单调递增（含成员失效）；每次呈现分配 `view_epoch`。
//! - 普通轮询只回小摘要，不打开投影门；只有复验按权威 run 状态和版本打开门。
//! - 页面用一次性 `page_token`，status 的 ACK 按原票归还；单页在途。

#![allow(
    clippy::cast_possible_truncation,
    reason = "状态机版本/计数换算与字段命名"
)]
#![allow(clippy::cast_sign_loss, reason = "状态机版本/计数换算与字段命名")]
#![allow(clippy::cast_precision_loss, reason = "状态机版本/计数换算与字段命名")]
#![allow(clippy::cast_possible_wrap, reason = "状态机版本/计数换算与字段命名")]
#![allow(clippy::cast_lossless, reason = "状态机版本/计数换算与字段命名")]
#![allow(clippy::doc_markdown, reason = "状态机版本/计数换算与字段命名")]
#![allow(clippy::struct_field_names, reason = "状态机版本/计数换算与字段命名")]
use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use super::rules::{CheckOptions, ItemState, Suggestion};

/// 意图号：WebView 在 invoke 前分配，单调递增，跨撤销不复用。
pub type IntentId = u64;
/// 运行号：服务接受启动后分配，重查换新号。
pub type RunId = u64;
/// 结果修订：权威快照每次落定/失效递增。
pub type ResultRevision = u64;
/// 视图呈现代次：同一 run 的每次打开递增。
pub type ViewEpoch = u64;

/// 一个已冻结的检查范围（启动时从工作区清单快照，不随切图/筛选变化）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrozenGroup {
    pub workspace_id: String,
    pub binding_generation: u64,
    /// 组内有序条目 ID（照片身份），已去重。
    pub photo_ids: Vec<String>,
}

/// start/重查请求（含发起前意图号）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CullingIntent {
    pub intent: IntentId,
    pub group: FrozenGroup,
    /// true 表示对同一活动 run 的重查；false 为全新启动。
    pub refresh: bool,
    /// V3-13/3.4：本次启用的检查项，冻结进 run。
    pub checks: CheckOptions,
    /// V3-13/3.2：true 表示只补上轮失败/未完成项并复用成功项特征。
    pub retry_failed: bool,
}

/// 活动 run 的运行状态（小摘要，可高频轮询）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CullingStatus {
    pub run_id: RunId,
    pub intent: IntentId,
    pub phase: String,
    pub checked: u32,
    pub total: u32,
    /// 整组能力不可用的原因码（如闭眼供应者不可用），空为无。
    pub group_unavailable: Vec<String>,
    pub result_revision: ResultRevision,
    pub has_result: bool,
    /// V3-13/3.2：本轮失败/不可用的项数，供「重试未完成」判断与说明；0 表示无失败项。
    pub failed_count: u32,
}

/// 一条建议的线上投影（只含稳定码与对端 photo_id）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SuggestionWire {
    pub kind: String,
    pub reason: String,
    pub counterpart: Option<String>,
    /// V3-13/2.5：闭眼命中的脸框 [x, y, w, h]，供复核定位；无位置为空。
    pub face_box: Option<[f64; 4]>,
}

impl From<Suggestion> for SuggestionWire {
    fn from(s: Suggestion) -> Self {
        Self {
            kind: s.kind.as_str().to_string(),
            reason: s.reason.to_string(),
            counterpart: s.counterpart,
            face_box: s.face_box,
        }
    }
}

/// 一张照片的检查投影。状态二元组为 (类别, 状态)。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemWire {
    pub photo_id: String,
    /// 已检查完成且无建议时为空；有建议逐条列出。
    pub suggestions: Vec<SuggestionWire>,
    /// 各项状态，供区分完成/不判/失败/取消。
    pub states: Vec<(String, String)>,
}

/// 一个可见检查视图：绑定某次呈现的 epoch 与它看到的权威结果版本。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CullingView {
    pub run_id: RunId,
    pub view_epoch: ViewEpoch,
    /// 打开门时核对的权威结果版本。
    pub result_revision: ResultRevision,
}

/// 一次结果页回执：一次性 token + 该页条目。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CullingPage {
    pub run_id: RunId,
    pub view_epoch: ViewEpoch,
    pub result_revision: ResultRevision,
    pub page_token: u64,
    pub last: bool,
    pub items: Vec<ItemWire>,
}

/// accept/start 的回执。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CullingAccepted {
    pub run_id: RunId,
    pub intent: IntentId,
    pub already_running: bool,
    /// V3-13/3.4：本轮冻结的检查项开关，交给执行层门控规则与 Vision 请求。
    pub checks: CheckOptions,
    /// V3-13/3.2：是否只补失败项并复用上轮特征。
    pub retry_failed: bool,
}

/// 内部一条落定结果。
#[derive(Debug, Clone, PartialEq)]
struct Settled {
    revision: ResultRevision,
    group: FrozenGroup,
    items: Vec<ItemWire>,
    /// 已失效的成员：撤它及所有以它为对端的建议。
    invalidated: HashSet<String>,
}

/// run 的内部记录。
#[derive(Debug, Clone, PartialEq)]
struct Run {
    run_id: RunId,
    intent: IntentId,
    group: FrozenGroup,
    phase: &'static str,
    checked: u32,
    group_unavailable: Vec<&'static str>,
    checks: CheckOptions,
    /// 已撤销（旧 run 没有票资格）。
    superseded: bool,
}

/// C28 状态机的纯核心。所有方法短临界区调用，业务与 IO 在门外。
#[derive(Debug)]
pub struct CullingStateMachine {
    next_intent: IntentId,
    next_run: RunId,
    next_view: ViewEpoch,
    next_page: u64,
    /// 当前活动 run；None 表示无检查。
    active: Option<Run>,
    /// 已被撤销的意图水位：<= 该值的 Start 迟到也不得运行。
    cancelled_high: IntentId,
    /// 已接受意图 -> run（幂等登记，同意图重复 start 返回同一票）。
    accepted: HashMap<IntentId, RunId>,
    settled: Option<Settled>,
    /// 当前投影门：只有复验成功登记后才打开。
    projection: Option<CullingView>,
    /// 单页在途：token -> 视图，ACK 后释放。
    in_flight_page: Option<(u64, ViewEpoch)>,
}

impl Default for CullingStateMachine {
    fn default() -> Self {
        Self {
            next_intent: 1,
            next_run: 1,
            next_view: 1,
            next_page: 1,
            active: None,
            cancelled_high: 0,
            accepted: HashMap::new(),
            settled: None,
            projection: None,
            in_flight_page: None,
        }
    }
}

impl CullingStateMachine {
    /// WebView 在 invoke 前分配意图号（作用域明确、单调、跨撤销不复用）。
    #[must_use]
    pub fn alloc_intent(&mut self) -> IntentId {
        let id = self.next_intent;
        self.next_intent = self.next_intent.wrapping_add(1);
        id
    }

    /// 按原意图撤销：可在收到 runId 前调用，记水位防止旧 Start 晚到。
    /// 返回是否实际撤销了活动 run 或待处理意图。
    pub fn cancel(&mut self, intent: IntentId) -> bool {
        if intent <= self.cancelled_high {
            return false;
        }
        self.cancelled_high = intent;
        if let Some(run) = self.active.as_mut()
            && run.intent == intent
            && !matches!(run.phase, "settled" | "failed")
        {
            run.superseded = true;
            run.phase = "stopping";
        }
        true
    }

    /// 接受一个启动/重查意图。返回 `None` 表示该意图已被撤销或已被新意图取代。
    ///
    /// 同意图重复调用幂等返回同一 run（already_running）。重查换 runId 并撤掉旧票。
    pub fn accept(&mut self, intent: CullingIntent) -> Option<CullingAccepted> {
        if intent.intent <= self.cancelled_high {
            return None;
        }
        if let Some(run_id) = self.accepted.get(&intent.intent) {
            return Some(CullingAccepted {
                run_id: *run_id,
                intent: intent.intent,
                already_running: true,
                checks: self.active.as_ref()?.checks,
                retry_failed: intent.retry_failed,
            });
        }
        // 迟到启动：意图小于当前活动 run 的意图，不能取代新组。
        if let Some(current) = &self.active
            && intent.intent < current.intent
        {
            return None;
        }
        if intent.retry_failed
            && self.active.as_ref().is_none_or(|run| {
                run.group != intent.group
                    || run.checks != intent.checks
                    || !matches!(run.phase, "settled" | "cancelled" | "failed")
            })
        {
            return None;
        }
        // 重试的轻量复用由执行器持有，投影只归属新任务。
        self.settled = None;
        self.accepted.clear();
        let run_id = self.next_run;
        self.next_run = self.next_run.wrapping_add(1);
        self.active = Some(Run {
            run_id,
            intent: intent.intent,
            group: intent.group,
            phase: "queued",
            checked: 0,
            group_unavailable: Vec::new(),
            checks: intent.checks,
            superseded: false,
        });
        self.accepted.insert(intent.intent, run_id);
        // 启动即关投影门；旧结果在复验打开新门前不可直出。
        self.projection = None;
        self.in_flight_page = None;
        Some(CullingAccepted {
            run_id,
            intent: intent.intent,
            already_running: false,
            checks: intent.checks,
            retry_failed: intent.retry_failed,
        })
    }

    /// 活动 run 是否仍持有发布资格（未在撤销水位以下、未 superseded）。
    #[must_use]
    pub fn run_is_current(&self, run_id: RunId) -> bool {
        self.active
            .as_ref()
            .is_some_and(|r| r.run_id == run_id && !r.superseded)
    }

    pub(crate) fn cancelled(&mut self, run_id: RunId) {
        if let Some(run) = &mut self.active
            && run.run_id == run_id
            && run.phase == "stopping"
        {
            run.phase = "cancelled";
            if let Some(settled) = &mut self.settled {
                for item in &mut settled.items {
                    for (_, state) in &mut item.states {
                        if state == "pending" {
                            *state = "cancelled".into();
                        }
                    }
                }
                settled.revision += 1;
            }
            self.suspend_display();
        }
    }

    /// 更新小摘要阶段与计数。只对当前 run 生效，迟到回包不能覆盖新状态。
    pub fn update_progress(
        &mut self,
        run_id: RunId,
        phase: &'static str,
        checked: u32,
        total: u32,
        group_unavailable: Vec<&'static str>,
    ) -> bool {
        let Some(run) = self.active.as_mut() else {
            return false;
        };
        if run.run_id != run_id || run.superseded {
            return false;
        }
        run.phase = phase;
        run.checked = checked.min(total);
        let _ = total;
        run.group_unavailable = group_unavailable;
        true
    }

    /// 落定一份结果快照（版本单调）。只有当前 run 能落定；被引用的成员对端必须存在。
    pub fn settle(&mut self, run_id: RunId, items: Vec<ItemWire>) -> bool {
        if !self.run_is_current(run_id) {
            return false;
        }
        let group = self.active.as_ref().map_or_else(
            || FrozenGroup {
                workspace_id: String::new(),
                binding_generation: 0,
                photo_ids: Vec::new(),
            },
            |r| r.group.clone(),
        );
        let revision = self.next_revision();
        self.settled = Some(Settled {
            revision,
            group,
            items,
            invalidated: HashSet::new(),
        });
        if let Some(run) = self.active.as_mut() {
            run.phase = "settled";
        }
        true
    }

    /// V3-13/3.1：增量落定单张结果。已存在同 photo_id 则替换，否则追加；推进结果版本。
    /// 只有当前 run 可落定，迟到 run 无效。用于逐张发布有效结果，前端可在任务进行中看到提示。
    pub fn settle_incremental(&mut self, run_id: RunId, item: ItemWire) -> bool {
        if !self.run_is_current(run_id) {
            return false;
        }
        let group = self.active.as_ref().map_or_else(
            || FrozenGroup {
                workspace_id: String::new(),
                binding_generation: 0,
                photo_ids: Vec::new(),
            },
            |r| r.group.clone(),
        );
        let revision = self.next_revision();
        let mut settled = self.settled.take().unwrap_or(Settled {
            revision,
            group,
            items: Vec::new(),
            invalidated: HashSet::new(),
        });
        if let Some(existing) = settled
            .items
            .iter_mut()
            .find(|x| x.photo_id == item.photo_id)
        {
            *existing = item;
        } else {
            settled.items.push(item);
        }
        settled.revision = revision;
        self.settled = Some(settled);
        // 增量发布关闭当前投影门与在途页，视图需重新复验以看到新版本。
        self.projection = None;
        self.in_flight_page = None;
        true
    }

    fn next_revision(&mut self) -> ResultRevision {
        self.settled.as_ref().map_or(1, |s| s.revision + 1)
    }

    /// 成员失效：推进结果版本，撤该成员及所有以它为对端的建议，撤其"已检查"事实。
    /// 无效成员在同一结果里变成 `unavailable`，正常照片不受影响。
    pub fn invalidate_member(&mut self, photo_id: &str) -> bool {
        let Some(settled) = self.settled.as_mut() else {
            return false;
        };
        if settled.invalidated.contains(photo_id) {
            return false;
        }
        settled.invalidated.insert(photo_id.to_string());
        for item in &mut settled.items {
            if item.photo_id == photo_id {
                item.suggestions.clear();
                item.states = vec![(
                    "all".to_string(),
                    ItemState::Unavailable.as_str().to_string(),
                )];
            } else {
                item.suggestions
                    .retain(|s| s.counterpart.as_deref() != Some(photo_id));
            }
        }
        settled.revision = settled.revision.saturating_add(1);
        // 失效让当前投影与在途页过期。
        self.projection = None;
        self.in_flight_page = None;
        true
    }

    /// 小摘要：普通轮询只取它，不打开投影门、不重发结果页。
    #[must_use]
    pub fn status(&self) -> Option<CullingStatus> {
        let run = self.active.as_ref()?;
        Some(CullingStatus {
            run_id: run.run_id,
            intent: run.intent,
            phase: run.phase.to_string(),
            checked: run.checked,
            total: run.group.photo_ids.len() as u32,
            group_unavailable: run
                .group_unavailable
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
            result_revision: self.settled.as_ref().map_or(0, |s| s.revision),
            has_result: self.settled.is_some(),
            failed_count: if matches!(run.phase, "cancelled" | "failed") {
                (run.group.photo_ids.len() as u32)
                    .saturating_sub(run.checked)
                    .max(1)
            } else {
                self.settled.as_ref().map_or(0, |s| {
                    s.items
                        .iter()
                        .filter(|item| {
                            item.states.iter().any(|(_, state)| {
                                matches!(state.as_str(), "failed" | "unavailable")
                            })
                        })
                        .count() as u32
                })
            },
        })
    }

    /// 恢复可见时先关投影门，返回应登记的新视图。
    #[must_use]
    pub fn begin_view(&mut self, run_id: RunId) -> Option<CullingView> {
        let run = self.active.as_ref()?;
        if run.run_id != run_id {
            return None;
        }
        self.projection = None;
        self.in_flight_page = None;
        let view = CullingView {
            run_id,
            view_epoch: self.next_view,
            result_revision: self.settled.as_ref().map_or(0, |s| s.revision),
        };
        self.next_view = self.next_view.wrapping_add(1);
        Some(view)
    }

    /// 复验完成登记：只有权威 run 仍当前、视图未过期、结果版本一致才打开投影门。
    /// 迟到的 V1 不能填 V2。返回是否打开。
    pub fn authorize_view(&mut self, view: &CullingView, current_revision: ResultRevision) -> bool {
        if self
            .active
            .as_ref()
            .is_none_or(|run| run.run_id != view.run_id)
            || view.view_epoch.wrapping_add(1) != self.next_view
        {
            return false;
        }
        let settled_revision = self.settled.as_ref().map_or(0, |s| s.revision);
        if view.result_revision != current_revision || settled_revision != current_revision {
            return false;
        }
        self.projection = Some(view.clone());
        true
    }

    /// 按有效视图取第一页（兼容旧调用）。
    pub fn take_page(&mut self, view: &CullingView, page_size: usize) -> Option<CullingPage> {
        self.take_page_from(view, page_size, 0)
    }

    /// V3-13/3.3：按可见成员偏移分批取页。单页在途与投影门约束不变；
    /// offset 超出结果数返回空页且 `last=true`。结果修订推进后视图绑定失效，旧偏移不覆盖新结果。
    pub fn take_page_from(
        &mut self,
        view: &CullingView,
        page_size: usize,
        offset: usize,
    ) -> Option<CullingPage> {
        // 必须是当前投影门、同一视图、未过期的版本。
        let gate = self.projection.as_ref()?;
        if gate.run_id != view.run_id
            || gate.view_epoch != view.view_epoch
            || gate.result_revision != view.result_revision
        {
            return None;
        }
        if self.in_flight_page.is_some() {
            return None; // 单页在途
        }
        let settled = self.settled.as_ref()?;
        let start = offset.min(settled.items.len());
        let end = (start + page_size).min(settled.items.len());
        let items = settled.items[start..end].to_vec();
        let token = self.next_page;
        self.next_page = self.next_page.wrapping_add(1);
        self.in_flight_page = Some((token, view.view_epoch));
        Some(CullingPage {
            run_id: view.run_id,
            view_epoch: view.view_epoch,
            result_revision: settled.revision,
            page_token: token,
            last: end >= settled.items.len(),
            items,
        })
    }

    /// V3-13/3.3：按可见成员 ID 列表取一页（分批，单页在途）。
    /// 只返回当前结果中存在于 `ids` 的条目，顺序遵循 `ids`（本轮浏览顺序）；
    /// 被筛选隐藏的成员自然不进入。版本/视图门与偏移取页一致。
    pub fn take_page_for_ids(
        &mut self,
        view: &CullingView,
        ids: &[String],
        offset: usize,
        page_size: usize,
    ) -> Option<CullingPage> {
        let gate = self.projection.as_ref()?;
        if gate.run_id != view.run_id
            || gate.view_epoch != view.view_epoch
            || gate.result_revision != view.result_revision
        {
            return None;
        }
        if self.in_flight_page.is_some() {
            return None;
        }
        let settled = self.settled.as_ref()?;
        // 按 ids（本轮浏览顺序）逐项取，而不是按 settled 存储顺序过滤。
        let by_id: HashMap<_, _> = settled
            .items
            .iter()
            .map(|item| (item.photo_id.as_str(), item))
            .collect();
        let visible: Vec<&ItemWire> = ids
            .iter()
            .filter_map(|id| by_id.get(id.as_str()).copied())
            .collect();
        let start = offset.min(visible.len());
        let end = (start + page_size).min(visible.len());
        let items = visible[start..end]
            .iter()
            .map(|item| (*item).clone())
            .collect();
        let token = self.next_page;
        self.next_page = self.next_page.wrapping_add(1);
        self.in_flight_page = Some((token, view.view_epoch));
        Some(CullingPage {
            run_id: view.run_id,
            view_epoch: view.view_epoch,
            result_revision: settled.revision,
            page_token: token,
            last: end >= visible.len(),
            items,
        })
    }

    /// 按原票 ACK 一页（无论采用还是丢弃，实际收取后都归还单页在途）。
    pub fn ack_page(&mut self, token: u64) -> bool {
        if self.in_flight_page.is_some_and(|(t, _)| t == token) {
            self.in_flight_page = None;
            true
        } else {
            false
        }
    }

    /// V3-13/R1：同来源进修图只收起展示。关闭投影门与在途页，但保留活动 run、
    /// 结果修订、已接受意图与取消水位，返回时可用同一 run 重新复验展示。
    pub fn suspend_display(&mut self) {
        self.projection = None;
        self.in_flight_page = None;
    }

    /// 显式停止（无更多意图跟进时清空活动 run）。
    pub fn finish(&mut self, run_id: RunId) -> bool {
        if self.active.as_ref().is_some_and(|r| r.run_id == run_id) {
            self.active = None;
            self.projection = None;
            self.in_flight_page = None;
            true
        } else {
            false
        }
    }

    /// 工作区更换整体失效：撤所有票、结果与视图。
    pub fn reset_workspace(&mut self) {
        *self = Self {
            next_intent: self.next_intent,
            next_run: self.next_run,
            next_view: self.next_view,
            next_page: self.next_page,
            cancelled_high: self.next_intent.saturating_sub(1).max(self.cancelled_high),
            ..Self::default()
        };
    }
}

/// 把纯规则输出组装成 ItemWire（小工具，供执行层调用）。
#[must_use]
pub fn item_wire(
    photo_id: String,
    suggestions: Vec<Suggestion>,
    states: Vec<(ItemState, &'static str)>,
) -> ItemWire {
    ItemWire {
        photo_id,
        suggestions: suggestions.into_iter().map(Into::into).collect(),
        states: states
            .into_iter()
            .map(|(state, category)| (category.to_string(), state.as_str().to_string()))
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(id: &str) -> FrozenGroup {
        FrozenGroup {
            workspace_id: id.to_string(),
            binding_generation: 1,
            photo_ids: vec!["a".into(), "b".into()],
        }
    }

    fn item(id: &str) -> ItemWire {
        ItemWire {
            photo_id: id.into(),
            suggestions: Vec::new(),
            states: vec![("all".into(), "completed".into())],
        }
    }

    /// 分配一个新意图、启动、落定、开视图。返回 (`run_id`, view)。
    fn settle_view(m: &mut CullingStateMachine) -> (RunId, CullingView) {
        let intent = m.alloc_intent();
        let accepted = m
            .accept(CullingIntent {
                intent,
                group: group("w1"),
                refresh: false,
                checks: CheckOptions::default(),
                retry_failed: false,
            })
            .unwrap();
        let run = accepted.run_id;
        assert!(m.settle(run, vec![item("a"), item("b")]));
        let v = m.begin_view(run).unwrap();
        assert!(m.authorize_view(&v, v.result_revision));
        (run, v)
    }

    #[test]
    fn cancel_before_run_id_blocks_late_start() {
        let mut m = CullingStateMachine::default();
        let intent = m.alloc_intent(); // 1
        assert!(m.cancel(intent));
        let accepted = m.accept(CullingIntent {
            intent,
            group: group("w1"),
            refresh: false,
            checks: CheckOptions::default(),
            retry_failed: false,
        });
        assert!(accepted.is_none(), "撤销的意图晚到不得启动");
        assert!(m.status().is_none());
    }

    #[test]
    fn duplicate_intent_is_idempotent() {
        let mut m = CullingStateMachine::default();
        let i = m.alloc_intent();
        let a1 = m
            .accept(CullingIntent {
                intent: i,
                group: group("w1"),
                refresh: false,
                checks: CheckOptions::default(),
                retry_failed: false,
            })
            .unwrap();
        let a2 = m
            .accept(CullingIntent {
                intent: i,
                group: group("w2"),
                refresh: false,
                checks: CheckOptions::default(),
                retry_failed: false,
            })
            .unwrap();
        // 同一意图幂等返回同一票（run/intent 相同），只有 already_running 标记不同。
        assert_eq!(a1.run_id, a2.run_id);
        assert_eq!(a1.intent, a2.intent);
        assert!(!a1.already_running && a2.already_running);
    }

    #[test]
    fn refresh_changes_run_and_revokes_old_publish() {
        let mut m = CullingStateMachine::default();
        let (_, v1) = settle_view(&mut m);
        let page = m.take_page(&v1, 1).unwrap();
        assert_eq!(page.items.len(), 1);
        assert!(!page.last);

        let i2 = m.alloc_intent();
        let a2 = m
            .accept(CullingIntent {
                intent: i2,
                group: group("w1"),
                refresh: true,
                checks: CheckOptions::default(),
                retry_failed: false,
            })
            .unwrap();
        assert_eq!(a2.run_id, 2);
        // 旧 run 的投影门与在途页都失效。
        assert!(m.take_page(&v1, 1).is_none());
        assert!(!m.run_is_current(v1.run_id));
        // 旧 run 的迟到进度/落定不能覆盖新状态。
        assert!(!m.update_progress(1, "settled", 99, 2, vec![]));
        assert!(!m.settle(1, vec![item("x")]));
    }

    #[test]
    fn status_never_opens_projection() {
        let mut m = CullingStateMachine::default();
        let i = m.alloc_intent();
        let a = m
            .accept(CullingIntent {
                intent: i,
                group: group("w1"),
                refresh: false,
                checks: CheckOptions::default(),
                retry_failed: false,
            })
            .unwrap();
        m.update_progress(a.run_id, "reading", 1, 2, vec![]);
        m.settle(a.run_id, vec![item("a"), item("b")]);
        let _status = m.status().unwrap();
        // 没有 begin_view + authorize_view，取页失败。
        let forged = CullingView {
            run_id: a.run_id,
            view_epoch: 1,
            result_revision: 1,
        };
        assert!(m.take_page(&forged, 4).is_none());
    }

    #[test]
    fn late_v1_cannot_fill_v2_after_invalidation() {
        let mut m = CullingStateMachine::default();
        let (run, v1) = settle_view(&mut m);
        // 成员失效推进结果版本并关投影门。
        assert!(m.invalidate_member("b"));
        let status = m.status().unwrap();
        assert_eq!(status.result_revision, 2);
        // V1 复验按旧版本登记：不能打开。
        assert!(!m.authorize_view(&v1, v1.result_revision));
        // V2 重新可见并复验：打开，且不展示 B 的旧建议。
        let v2 = m.begin_view(run).unwrap();
        assert_eq!(v2.result_revision, 2);
        assert!(m.authorize_view(&v2, 2));
        let page = m.take_page(&v2, 8).unwrap();
        let b = page.items.iter().find(|x| x.photo_id == "b").unwrap();
        assert_eq!(b.suggestions.len(), 0);
        assert_eq!(b.states[0].1, "unavailable");
    }

    #[test]
    fn incremental_settle_publishes_partial_and_counts_failed() {
        // V3-13/3.1/3.2：逐张增量落定推进版本，失败项计入待重试数。
        let mut m = CullingStateMachine::default();
        let intent = m.alloc_intent();
        let run = m
            .accept(CullingIntent {
                intent,
                group: group("w1"),
                refresh: false,
                checks: CheckOptions::default(),
                retry_failed: false,
            })
            .unwrap()
            .run_id;
        let mut ok = item("a");
        ok.states = vec![("all".into(), "completed".into())];
        let mut bad = item("b");
        bad.states = vec![("all".into(), "failed".into())];
        assert!(m.settle_incremental(run, ok));
        assert_eq!(m.status().unwrap().result_revision, 1);
        assert!(m.settle_incremental(run, bad));
        assert_eq!(m.status().unwrap().result_revision, 2);
        let status = m.status().unwrap();
        assert_eq!(status.failed_count, 1);
        assert!(status.has_result);
        // 迟到 run 不能增量落定。
        assert!(!m.settle_incremental(run + 9, item("x")));
    }

    #[test]
    fn page_for_ids_respects_visible_order_and_offset() {
        // V3-13/3.3：按可见成员 ID 分批取页，隐藏项不进入，偏移翻页按可见顺序。
        let mut m = CullingStateMachine::default();
        let (_, v) = settle_view(&mut m); // items: a, b
        let ids = vec!["b".to_string(), "a".to_string()]; // 当前可见顺序反转
        let p1 = m.take_page_for_ids(&v, &ids, 0, 1).unwrap();
        assert_eq!(p1.items[0].photo_id, "b");
        assert!(!p1.last);
        assert!(m.ack_page(p1.page_token));
        let p2 = m.take_page_for_ids(&v, &ids, 1, 1).unwrap();
        assert_eq!(p2.items[0].photo_id, "a");
        assert!(p2.last);
        assert!(m.ack_page(p2.page_token));

        // 隐藏项 a 后，可见只剩 b，偏移 1 越界返回空且 last。
        let only_b = vec!["b".to_string()];
        let empty = m.take_page_for_ids(&v, &only_b, 1, 1).unwrap();
        assert_eq!(empty.items, Vec::new());
        assert!(empty.last);
    }

    #[test]
    fn single_page_in_flight_and_ack_by_token() {
        let mut m = CullingStateMachine::default();
        let (_, v) = settle_view(&mut m);
        let p1 = m.take_page(&v, 1).unwrap();
        assert!(m.take_page(&v, 1).is_none(), "单页在途时不重发");
        assert!(m.ack_page(p1.page_token));
        assert!(!m.ack_page(p1.page_token), "重复 ACK 不改变");
        let p2 = m.take_page(&v, 1).unwrap();
        assert_ne!(p2.page_token, p1.page_token);
    }

    #[test]
    fn suspend_display_keeps_run_and_result_for_return() {
        // V3-13/R1：同来源进修图只收起展示，返回可用同一 run 重新复验。
        let mut m = CullingStateMachine::default();
        let (run, v1) = settle_view(&mut m);
        let page = m.take_page(&v1, 8).unwrap();
        assert!(m.ack_page(page.page_token));

        m.suspend_display();
        let status = m.status().unwrap();
        assert_eq!(status.run_id, run);
        assert!(status.has_result, "进修图不丢结果");
        assert!(m.run_is_current(run), "活动轮仍在");
        // 收起期间旧投影门关闭。
        assert!(m.take_page(&v1, 8).is_none());
        // 返回重新 begin_view：同一 run、同一结果版本可复验取页。
        let v2 = m.begin_view(run).unwrap();
        assert_eq!(v2.result_revision, v1.result_revision);
        assert!(m.authorize_view(&v2, v2.result_revision));
        assert_eq!(m.take_page(&v2, 8).unwrap().items.len(), 2);
    }

    #[test]
    fn workspace_change_resets_everything() {
        let mut m = CullingStateMachine::default();
        let _ = settle_view(&mut m);
        m.reset_workspace();
        assert!(m.status().is_none());
        // 意图号不再复用：reset 前已分配到 1，reset 后下一个必须更大。
        assert!(m.alloc_intent() > 1);
    }
}
