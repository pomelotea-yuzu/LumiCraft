//! C22 D4 · 统一退出意图：窗口关闭与应用退出共用同一状态机。
//!
//! 原生回调只在这里登记意图与仲裁，不同步等任务、保存或归档清理。退出先赢则
//! 拒绝新出片／重试；接纳先赢则由后续导出请求按自身身份纳入等待或停止。最终
//! 关闭与「留下」在同代短仲裁里分先后，只有工作区锁实际释放才放行原生终结。

use crate::error::ServiceError;
use crate::{EditorService, lock};

/// 原生终结类型。一次放行只能完成发起的那一类，不能把 ⌘Q 变成关窗。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitKind {
    WindowClose,
    AppExit,
}

impl ExitKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::WindowClose => "window",
            Self::AppExit => "app",
        }
    }
}

/// 用户在有在办出片时的选择。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitChoice {
    Wait,
    Stop,
    Stay,
}

/// 退出状态机内部状态。只用枚举与计数，不含路径或像素。
#[derive(Debug, Clone, PartialEq, Eq)]
enum Phase {
    /// 无在途退出。
    Idle,
    /// 已登记意图，等待用户选择（有在办任务）。
    NeedChoice { generation: u64, kind: ExitKind },
    /// 已选择等待或停止，任务尚未落定。
    AwaitingTasks {
        generation: u64,
        kind: ExitKind,
        choice: ExitChoice,
        task_id: Option<u64>,
    },
    /// 任务落定，等待保存门与最终关闭仲裁。
    AwaitingFinal {
        generation: u64,
        kind: ExitKind,
        choice: ExitChoice,
    },
    /// 「留下」先赢：本轮解除，可继续编辑。
    Stayed { generation: u64 },
    /// 最终关闭先赢：等待工作区锁释放后放行原生终结。
    Finalizing { generation: u64, kind: ExitKind },
    /// 已放行原生终结；一次性许可已消费。
    Granted { generation: u64, kind: ExitKind },
}

#[derive(Debug)]
pub struct ExitState {
    phase: Phase,
    seq: u64,
}

impl Default for ExitState {
    fn default() -> Self {
        Self {
            phase: Phase::Idle,
            seq: 0,
        }
    }
}

/// 退出请求回执。前端据此显示等待/停止/留下或继续保存流程。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExitVerdict {
    pub generation: u64,
    pub kind: &'static str,
    /// `need-choice` / `awaiting` / `save-gate` / `stayed` / `granted` / `idle`。
    pub status: &'static str,
    pub active_task: Option<u64>,
    pub choice: Option<&'static str>,
}

impl ExitVerdict {
    fn of(state: &ExitState) -> Self {
        match &state.phase {
            Phase::Idle => Self {
                generation: state.seq,
                kind: "none",
                status: "idle",
                active_task: None,
                choice: None,
            },
            Phase::NeedChoice { generation, kind } => Self {
                generation: *generation,
                kind: kind.as_str(),
                status: "need-choice",
                active_task: None,
                choice: None,
            },
            Phase::AwaitingTasks {
                generation,
                kind,
                choice,
                task_id,
            } => Self {
                generation: *generation,
                kind: kind.as_str(),
                status: "awaiting",
                active_task: *task_id,
                choice: Some(choice.as_str()),
            },
            Phase::AwaitingFinal {
                generation,
                kind,
                choice,
            } => Self {
                generation: *generation,
                kind: kind.as_str(),
                status: "save-gate",
                active_task: None,
                choice: Some(choice.as_str()),
            },
            Phase::Stayed { generation } => Self {
                generation: *generation,
                kind: "none",
                status: "stayed",
                active_task: None,
                choice: Some("stay"),
            },
            Phase::Finalizing { generation, kind } => Self {
                generation: *generation,
                kind: kind.as_str(),
                status: "save-gate",
                active_task: None,
                choice: None,
            },
            Phase::Granted { generation, kind } => Self {
                generation: *generation,
                kind: kind.as_str(),
                status: "granted",
                active_task: None,
                choice: None,
            },
        }
    }
}

impl ExitChoice {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Wait => "wait",
            Self::Stop => "stop",
            Self::Stay => "stay",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "wait" => Some(Self::Wait),
            "stop" => Some(Self::Stop),
            "stay" => Some(Self::Stay),
            _ => None,
        }
    }
}

impl EditorService {
    /// 登记一次退出意图。重复退出不重置代次与选择；有在办任务则要求选择。
    /// `active_task` 由桌面壳按权威出片状态传入（批 ID）。
    #[must_use]
    pub fn begin_exit(&self, kind: ExitKind, active_task: Option<u64>) -> ExitVerdict {
        let Ok(mut state) = lock(&self.exit) else {
            return ExitVerdict::of(&ExitState::default());
        };
        // 已有在途意图：重复退出只回当前状态，不重建确认。
        if state.phase != Phase::Idle {
            return ExitVerdict::of(&state);
        }
        state.seq = state.seq.saturating_add(1);
        let generation = state.seq;
        state.phase = match active_task {
            Some(_task_id) => Phase::NeedChoice { generation, kind },
            None => Phase::Finalizing { generation, kind },
        };
        // 有任务时把 task_id 留在 verdict 里（由返回时按 phase 填）。
        let verdict = if let Some(task_id) = active_task {
            ExitVerdict {
                generation,
                kind: kind.as_str(),
                status: "need-choice",
                active_task: Some(task_id),
                choice: None,
            }
        } else {
            ExitVerdict {
                generation,
                kind: kind.as_str(),
                status: "save-gate",
                active_task: None,
                choice: None,
            }
        };
        drop(state);
        verdict
    }

    /// 有在办任务时的选择。按代次核验；「留下」先赢则本轮立即解除。
    #[must_use]
    pub fn choose_exit(&self, generation: u64, choice: &str) -> ExitVerdict {
        let Ok(mut state) = lock(&self.exit) else {
            return ExitVerdict::of(&ExitState::default());
        };
        let phase = state.phase.clone();
        let Some(choice) = ExitChoice::parse(choice) else {
            return ExitVerdict::of(&state);
        };
        // R17：留下可在不可逆收尾前先赢，从 NeedChoice / AwaitingTasks /
        // AwaitingFinal / Finalizing 任一等待态都能解除本轮。
        if choice == ExitChoice::Stay {
            let in_window = matches!(
                phase,
                Phase::NeedChoice { generation: g, .. }
                    | Phase::AwaitingTasks { generation: g, .. }
                    | Phase::AwaitingFinal { generation: g, .. }
                    | Phase::Finalizing { generation: g, .. }
                    if g == generation
            );
            if in_window {
                state.phase = Phase::Stayed { generation };
            }
            return ExitVerdict::of(&state);
        }
        let kind = match phase {
            Phase::NeedChoice {
                generation: g,
                kind,
            } if g == generation => kind,
            Phase::AwaitingTasks {
                generation: g,
                kind,
                ..
            } if g == generation => kind,
            _ => return ExitVerdict::of(&state),
        };
        state.phase = Phase::AwaitingTasks {
            generation,
            kind,
            choice,
            task_id: None,
        };
        ExitVerdict::of(&state)
    }

    /// 任务落定：等待/停止两条腿在权威终态后推进到保存门。
    #[must_use]
    pub fn exit_tasks_settled(&self, generation: u64) -> ExitVerdict {
        let Ok(mut state) = lock(&self.exit) else {
            return ExitVerdict::of(&ExitState::default());
        };
        let phase = state.phase.clone();
        if let Phase::AwaitingTasks {
            generation: g,
            kind,
            choice,
            ..
        } = phase
            && g == generation
        {
            state.phase = Phase::AwaitingFinal {
                generation,
                kind,
                choice,
            };
        }
        ExitVerdict::of(&state)
    }

    /// 最终关闭与留下同代仲裁。留下先赢就不触发不可逆收尾；最终关闭先赢则进入收尾。
    /// 只有 `final_close` 为真且本代仍在等待，才切到 Finalizing。
    #[must_use]
    pub fn settle_exit_final(&self, generation: u64, final_close: bool) -> ExitVerdict {
        let Ok(mut state) = lock(&self.exit) else {
            return ExitVerdict::of(&ExitState::default());
        };
        let phase = state.phase.clone();
        match phase {
            Phase::AwaitingFinal {
                generation: g,
                kind,
                ..
            } if g == generation && final_close => {
                state.phase = Phase::Finalizing { generation, kind };
            }
            Phase::AwaitingFinal { generation: g, .. } if g == generation => {
                state.phase = Phase::Stayed { generation };
            }
            Phase::Finalizing { generation: g, .. } if g == generation && !final_close => {
                state.phase = Phase::Stayed { generation };
            }
            _ => {}
        }
        ExitVerdict::of(&state)
    }

    /// 工作区锁实际释放后由原生回入点消费一次性许可。
    #[must_use]
    pub fn grant_exit(&self, generation: u64) -> ExitVerdict {
        let Ok(mut state) = lock(&self.exit) else {
            return ExitVerdict::of(&ExitState::default());
        };
        if let Phase::Finalizing {
            generation: g,
            kind,
        } = state.phase.clone()
            && g == generation
        {
            state.phase = Phase::Granted { generation, kind };
        }
        ExitVerdict::of(&state)
    }

    /// 新一轮退出是否可再次发起（Stayed/Granted/Idle 均可重开，代次前进）。
    #[must_use]
    pub fn exit_verdict(&self) -> ExitVerdict {
        lock(&self.exit).map_or_else(
            |_| ExitVerdict::of(&ExitState::default()),
            |state| ExitVerdict::of(&state),
        )
    }

    /// 接纳门：退出意图先赢时拒绝新出片／重试。返回稳定错误码供命令层使用。
    ///
    /// # Errors
    ///
    /// 退出意图在途或已放行时返回 `service.busy.exit`；锁不可用时返回 fault。
    pub fn require_exit_admission(&self) -> Result<(), ServiceError> {
        let state = lock(&self.exit).map_err(|_| ServiceError::Fault("exit.state"))?;
        match state.phase {
            Phase::NeedChoice { .. }
            | Phase::AwaitingTasks { .. }
            | Phase::AwaitingFinal { .. }
            | Phase::Finalizing { .. }
            | Phase::Granted { .. } => Err(ServiceError::Busy("exit")),
            Phase::Idle | Phase::Stayed { .. } => Ok(()),
        }
    }

    /// 清除本轮（测试与重新开局用）：仅 Idle/Stayed/Granted 可重置。
    pub fn reset_exit(&self) {
        if let Ok(mut state) = lock(&self.exit)
            && matches!(
                state.phase,
                Phase::Idle | Phase::Stayed { .. } | Phase::Granted { .. }
            )
        {
            state.phase = Phase::Idle;
        }
    }
}
