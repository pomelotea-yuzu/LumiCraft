//! C32-01 实机等待链取证：只在 `LUMICRAFT_C32_TRACE=1` 时开放。
//!
//! 用真实 `EditorService::admit_task` 在同一进程、同一账本上跑一次受控的
//! 工作位争用：持有者先占唯一分析位，等待者在另一线程排队，持有者归还后
//! 等待者获准。返回的是同一账本的真实事件链，不是占位或模拟供应者。
//! 上层业务入口（交付单活批位、分析唯一在途票、前端预览串行）在 GUI 手势里
//! 通常先于协调层仲裁，所以这条链用正式准入接口在真机进程内定点取证；
//! GUI 三类同跑、有效帧与成片读回仍由 T14 真机脚本单独证明。

use std::sync::Arc;
use std::thread;
use std::time::Duration;

use lumicraft_service::{LedgerPhase, TaskClass, TaskPriority};
use tauri::State;

use crate::production::ProdState;

fn enabled() -> bool {
    std::env::var("LUMICRAFT_C32_TRACE").as_deref() == Ok("1")
}

/// 在真实调度器上跑一次受控争用，回读按同一任务身份串起的等待链。
///
/// 返回字段全是受控枚举／计数／稳定码，不含路径、文件名或私人内容。
pub fn trace_contention(state: &State<'_, ProdState>) -> Result<serde_json::Value, String> {
    if !enabled() {
        return Err("c32.trace.disabled".to_string());
    }
    let service = Arc::clone(&state.service);
    let holder = service
        .admit_task(
            TaskClass::Analysis,
            "trace:holder",
            Vec::new(),
            TaskPriority::Normal,
            Duration::from_secs(3),
        )
        .map_err(|e| e.stable_code().to_string())?;
    let holder_id = holder.id().get();

    let waiter_service = Arc::clone(&service);
    let waiter_thread = thread::spawn(move || {
        waiter_service.admit_task(
            TaskClass::Analysis,
            "trace:waiter",
            Vec::new(),
            TaskPriority::Normal,
            Duration::from_secs(3),
        )
    });
    // 让等待者先入队并真正睡在容量 condvar 上，再归还持有者的工作位。
    thread::sleep(Duration::from_millis(80));
    drop(holder);
    let waiter = waiter_thread
        .join()
        .map_err(|_| "c32.trace.thread".to_string())?
        .map_err(|e| e.stable_code().to_string())?;
    let waiter_id = waiter.id().get();
    drop(waiter);

    let ledger = service.ledger();
    let events = ledger.events();

    fn phases(events: &[lumicraft_service::LedgerEvent], id: u64) -> Vec<String> {
        events
            .iter()
            .filter(|e| e.task_id == id)
            .map(|e| e.phase.as_str().to_string())
            .collect()
    }

    let waiter_phases = phases(&events, waiter_id);
    let has = |p: LedgerPhase| waiter_phases.iter().any(|x| x == p.as_str());
    let ordered = {
        let idx = |p: LedgerPhase| waiter_phases.iter().position(|x| x == p.as_str());
        match (
            idx(LedgerPhase::Wait),
            idx(LedgerPhase::Wake),
            idx(LedgerPhase::Admit),
        ) {
            (Some(w), Some(k), Some(a)) => w < k && k < a,
            _ => false,
        }
    };
    let holder_phases = phases(&events, holder_id);
    let no_private = events.iter().all(|e| !e.code.contains('/'));

    Ok(serde_json::json!({
        "available": true,
        "holder": { "taskId": holder_id, "phases": holder_phases },
        "waiter": { "taskId": waiter_id, "phases": waiter_phases },
        "chainComplete": has(LedgerPhase::Wait)
            && has(LedgerPhase::Wake)
            && has(LedgerPhase::Admit)
            && ordered
            && holder_phases.iter().any(|p| p == LedgerPhase::Terminal.as_str()),
        "waitOrderedBeforeAdmit": ordered,
        "dropped": ledger.dropped(),
        "gapSinceBoot": ledger.has_gap_since(0),
        "privateFree": no_private,
    }))
}
