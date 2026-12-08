//! BR03 · 服务侧分析结果接纳与寿命仲裁。
//!
//! 这里只有合成供应者的内部测试接线，产品构建没有入口。真正的状态放在
//! [`crate::ServiceState`] 的 `analysis` 槽里，与账本、激活同锁失效；本模块只定义
//! 请求票、就绪结果、提供者接口和纯状态转移。

use std::sync::Arc;

use lumicraft_core::{
    ANALYSIS_SPEC_VERSION, AnalysisBinding, AnalysisRequestKey, COVERAGE_RESULT_TYPE, CoverageMap,
    CoverageRect,
};

use crate::budget::BudgetLease;
use crate::error::ServiceError;

/// 合成供应者声明的一张覆盖度图。实际尺寸由服务核算后先租后分配，供应者只填
/// 调用方给的有界缓冲，不能自己先分配完整结果再让服务核价。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CoverageDecl {
    pub width: u32,
    pub height: u32,
    pub rect: CoverageRect,
}

/// 内部测试用的供应者接口。core 不认识它，正式单张与批票也不查询它。
pub trait AnalysisProvider: Send + Sync + std::fmt::Debug {
    /// 供应者／解释版本，进分析输入键。
    fn version(&self) -> String;

    /// 声明这张结果的栅格尺寸与在 S 中的半开矩形。
    ///
    /// # Errors
    /// 请求类型／规格不受支持或尺寸不合法。
    fn declare(&self, request: &AnalysisRequestKey) -> Result<CoverageDecl, ServiceError>;

    /// 填充服务已经租好且有界的样点缓冲；长度必等于声明的 `width × height`。
    ///
    /// # Errors
    /// 供应失败；服务会把它当当前代次的一次明确错误回执。
    fn fill(&self, request: &AnalysisRequestKey, out: &mut [f32]) -> Result<(), ServiceError>;
}

impl CoverageDecl {
    /// 服务侧 checked 核算样点数与字节数；零尺寸、越界或溢出都拒绝。
    ///
    /// # Errors
    /// 声明的栅格与矩形不一致、数量溢出。
    pub fn validate(&self, source_size: (u32, u32)) -> Result<u64, ServiceError> {
        if self.width == 0
            || self.height == 0
            || self.rect.x0 >= self.rect.x1
            || self.rect.y0 >= self.rect.y1
            || self.rect.x1 > source_size.0
            || self.rect.y1 > source_size.1
        {
            return Err(ServiceError::Fault("analysis.decl"));
        }
        u64::from(self.width)
            .checked_mul(u64::from(self.height))
            .and_then(|n| n.checked_mul(std::mem::size_of::<f32>() as u64))
            .ok_or(ServiceError::Budget("analysis_overflow"))
    }
}

/// 一次登记：激活代次 + 分析代次 + 请求键。回执只有三者都仍是当前值时才能安装。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnalysisTicket {
    pub activation: u64,
    pub generation: u64,
    pub key: AnalysisRequestKey,
}

/// 就绪结果：规范蒙版与它的 Work 租约一起持有，随最后一份消费票归还。
#[derive(Debug, Clone)]
pub struct ReadyAnalysis {
    pub binding: AnalysisBinding,
    pub lease: Arc<BudgetLease>,
    pub activation: u64,
    pub generation: u64,
}

impl ReadyAnalysis {
    #[must_use]
    pub fn ticket(&self) -> AnalysisTicket {
        AnalysisTicket {
            activation: self.activation,
            generation: self.generation,
            key: self.binding.coverage.request().clone(),
        }
    }
}

/// 登记结果：同键复用、同键在途只报同一状态；异键遇到在途报忙且不排待办。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnalysisDecision {
    Ready(AnalysisTicket),
    Start(AnalysisTicket),
    /// 同键已有在途工作；只回报同一张票，不追加等待者。
    BusyTicket(AnalysisTicket),
    /// 异键遇到在途工作；明确忙，不排待办。
    Busy(&'static str),
}

/// 服务状态里的分析槽。它与账本共用 `state` 锁，所以失效是原子的。
#[derive(Debug, Default)]
pub struct AnalysisState {
    /// 当前确认输入对应的请求键；`None` 表示尚未登记或已离开会话。
    pub key: Option<AnalysisRequestKey>,
    /// 真实输入变更才推进；下游强度、视口与草稿不算。
    pub generation: u64,
    /// 当前槽归属的激活代次；即使就绪结果已被取走，换图也必须失效。
    pub activation: u64,
    /// 唯一在途位；失效任务仍持位到真实退出。
    pub in_flight: Option<AnalysisTicket>,
    pub ready: Option<ReadyAnalysis>,
    /// 当前代次的错误回执；同键在途和成功安装都不复用它。
    pub error: Option<(u64, String)>,
}

impl AnalysisState {
    /// 权威账本写点的同锁失效。键或激活真变了才推进代次、清就绪与错误；
    /// 仅草稿或视口变化不会走到这里。
    pub fn invalidate(&mut self, current: Option<&AnalysisRequestKey>, activation: u64) {
        let same = self.key.as_ref() == current && self.activation == activation;
        if !same {
            self.generation += 1;
            self.ready = None;
            self.error = None;
        }
        self.activation = activation;
        self.key = current.cloned();
    }

    /// 切图或离开会话：清掉可见结果，在途位由工作自己退出时释放。
    pub fn reset(&mut self) {
        self.generation += 1;
        self.key = None;
        self.ready = None;
        self.error = None;
    }

    /// 登记一次分析请求。
    #[must_use]
    pub fn request(&mut self, key: AnalysisRequestKey, activation: u64) -> AnalysisDecision {
        let same_key = self.key.as_ref() == Some(&key);
        if same_key {
            if let Some(ready) = &self.ready
                && ready.activation == activation
                && ready.generation == self.generation
            {
                return AnalysisDecision::Ready(ready.ticket());
            }
            if let Some(ticket) = &self.in_flight {
                return AnalysisDecision::BusyTicket(ticket.clone());
            }
        }
        if self.in_flight.is_some() {
            return AnalysisDecision::Busy("analysis");
        }
        self.generation += 1;
        self.activation = activation;
        self.key = Some(key.clone());
        self.ready = None;
        self.error = None;
        let ticket = AnalysisTicket {
            activation,
            generation: self.generation,
            key,
        };
        self.in_flight = Some(ticket.clone());
        AnalysisDecision::Start(ticket)
    }

    /// 结束一票但不安装 BR03 的测试消费者结果。C14 的真实候选集有自己的
    /// 有界存储，仍沿用这里的代次仲裁与唯一在途位。
    #[must_use]
    pub fn finish(&mut self, ticket: &AnalysisTicket, outcome: Result<(), String>) -> bool {
        let Some(active) = self.in_flight.as_ref() else {
            return false;
        };
        if active != ticket {
            return false;
        }
        let current = active.clone();
        self.in_flight = None;
        if self.generation != current.generation || self.key.as_ref() != Some(&current.key) {
            return false;
        }
        match outcome {
            Ok(()) => {
                self.error = None;
                true
            }
            Err(message) => {
                self.error = Some((current.generation, message));
                false
            }
        }
    }

    /// 回执回到同一接纳边界。只有当前在途票能安装；失败保留明确错误，
    /// 失效票退出时只释放占位，不改当前就绪或错误。
    #[must_use]
    pub fn install(
        &mut self,
        ticket: &AnalysisTicket,
        outcome: Result<(CoverageMap, Arc<BudgetLease>), String>,
    ) -> bool {
        let Some(active) = self.in_flight.as_ref() else {
            return false;
        };
        if active != ticket {
            return false;
        }
        let current = active.clone();
        self.in_flight = None;
        if self.generation != current.generation || self.key.as_ref() != Some(&current.key) {
            return false;
        }
        match outcome {
            Ok((coverage, lease)) => {
                let binding = AnalysisBinding {
                    coverage,
                    consumer_ev: 1.0,
                };
                self.ready = Some(ReadyAnalysis {
                    binding,
                    lease,
                    activation: current.activation,
                    generation: current.generation,
                });
                self.error = None;
                true
            }
            Err(message) => {
                self.error = Some((current.generation, message));
                false
            }
        }
    }
}

/// 规范结果类型与规格由这一层固定，平台供应者不能换一套解释。
#[must_use]
pub fn canonical_request(
    source_hex: &str,
    develop_key: &str,
    source_size: (u32, u32),
    provider_version: &str,
) -> AnalysisRequestKey {
    AnalysisRequestKey {
        source_hex: source_hex.to_string(),
        develop_key: develop_key.to_string(),
        source_size,
        result_type: COVERAGE_RESULT_TYPE.to_string(),
        provider_version: provider_version.to_string(),
        spec_version: ANALYSIS_SPEC_VERSION,
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn key(tag: &str) -> AnalysisRequestKey {
        canonical_request("src", "dev", (8, 8), tag)
    }

    #[test]
    fn same_key_reuses_and_busy_does_not_queue() {
        let mut state = AnalysisState::default();
        let k = key("v1");
        let AnalysisDecision::Start(ticket) = state.request(k.clone(), 7) else {
            panic!("首次请求应启动");
        };
        assert_eq!(
            state.request(k.clone(), 7),
            AnalysisDecision::BusyTicket(ticket.clone())
        );
        assert_eq!(
            state.request(key("v2"), 7),
            AnalysisDecision::Busy("analysis")
        );
        let decl = CoverageDecl {
            width: 2,
            height: 2,
            rect: CoverageRect {
                x0: 1,
                y0: 1,
                x1: 3,
                y1: 3,
            },
        };
        assert!(decl.validate((8, 8)).is_ok());
        let budget = Arc::new(crate::budget::ResourceBudget::new(
            crate::budget::BudgetConfig::default(),
        ));
        let lease = Arc::new(
            budget
                .try_acquire(crate::budget::BudgetKind::Work, 16)
                .unwrap(),
        );
        let coverage = CoverageMap::new(k.clone(), 2, 2, decl.rect, vec![0.5; 4].into()).unwrap();
        assert!(state.install(&ticket, Ok((coverage, lease))));
        assert_eq!(state.request(k, 7), AnalysisDecision::Ready(ticket));
    }

    #[test]
    fn true_input_change_advances_generation_but_view_does_not() {
        let mut state = AnalysisState::default();
        let k = key("v1");
        state.invalidate(Some(&k), 3);
        assert_eq!(state.generation, 1, "从无输入到有输入也是一次真变更");
        state.invalidate(Some(&k), 3);
        assert_eq!(state.generation, 1, "同键同激活不失效");
        state.invalidate(Some(&key("v2")), 3);
        assert_eq!(state.generation, 2, "供应规格或显影键变化必失效");
        state.invalidate(Some(&key("v2")), 4);
        assert_eq!(state.generation, 3, "换图必失效");
    }
}
