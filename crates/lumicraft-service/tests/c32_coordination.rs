//! C32-01/02/04：三类工作位准入、容量代次、账本事件回链与隐私的定向验证。
//! 用真实 `EditorService` 的调度器与账本；不跑性能、不用模拟帧冒充进展。

use std::sync::Arc;
use std::time::Duration;

use lumicraft_service::budget::BudgetConfig;
use lumicraft_service::faults::FaultInjector;
use lumicraft_service::ledger::LedgerPhase;
use lumicraft_service::{EditorService, TaskClass, TaskPriority};

fn service() -> EditorService {
    EditorService::with_config(BudgetConfig::default(), FaultInjector::none())
}

fn wait(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

#[test]
fn three_classes_have_independent_bounded_worker_slots() {
    // C32-01：三类各有独立工作位，互不挤占。
    let svc = Arc::new(service());
    let interactive = svc
        .admit_task(
            TaskClass::Interactive,
            "canvas",
            Vec::new(),
            TaskPriority::Normal,
            Duration::from_secs(1),
        )
        .unwrap();
    let delivery = svc
        .admit_task(
            TaskClass::Delivery,
            "export",
            Vec::new(),
            TaskPriority::Normal,
            Duration::from_secs(1),
        )
        .unwrap();
    let analysis = svc
        .admit_task(
            TaskClass::Analysis,
            "person",
            Vec::new(),
            TaskPriority::Normal,
            Duration::from_secs(1),
        )
        .unwrap();
    assert_eq!(svc.scheduler().occupancy(), [(0, 1), (0, 1), (0, 1)]);
    drop(interactive);
    drop(delivery);
    drop(analysis);
    assert_eq!(svc.scheduler().occupancy(), [(0, 0), (0, 0), (0, 0)]);
}

#[test]
fn waiting_task_is_admitted_after_holder_releases_without_lost_wakeup() {
    // C32-01/R08：等待者在冲突持有者归还后获准，代次推进可核对。
    let svc = Arc::new(service());
    let holder = svc
        .admit_task(
            TaskClass::Analysis,
            "hold",
            Vec::new(),
            TaskPriority::Normal,
            Duration::from_secs(1),
        )
        .unwrap();
    let s2 = Arc::clone(&svc);
    let waiter = std::thread::spawn(move || {
        s2.admit_task(
            TaskClass::Analysis,
            "wait",
            Vec::new(),
            TaskPriority::Normal,
            Duration::from_secs(2),
        )
    });
    wait(30);
    assert_eq!(svc.scheduler().occupancy()[2].0, 1, "等待者进入分析队列");
    let gen_before = svc.scheduler().generation();
    drop(holder);
    let permit = waiter.join().unwrap().unwrap();
    assert!(
        svc.scheduler().generation() > gen_before,
        "归还推进容量代次"
    );
    assert_eq!(permit.class(), TaskClass::Analysis);
    drop(permit);
}

#[test]
fn waiting_chain_is_recorded_with_one_task_identity() {
    // C32-01/C32-04：工作位争用产生的 wait→wake→admit→terminal 必须按同一身份回链，
    // 事件字段受控、无自由文本；这是实机等待链能被诊断取回的前提。
    let svc = Arc::new(service());
    let holder = svc
        .admit_task(
            TaskClass::Analysis,
            "hold",
            Vec::new(),
            TaskPriority::Normal,
            Duration::from_secs(1),
        )
        .unwrap();
    let holder_id = holder.id().get();
    let s2 = Arc::clone(&svc);
    let waiter = std::thread::spawn(move || {
        s2.admit_task(
            TaskClass::Analysis,
            "wait",
            Vec::new(),
            TaskPriority::Normal,
            Duration::from_secs(2),
        )
    });
    wait(30);
    drop(holder);
    let permit = waiter.join().unwrap().unwrap();
    let waiter_id = permit.id().get();
    drop(permit);

    let events = svc.ledger().events();
    let phases_of = |id| -> Vec<_> {
        events
            .iter()
            .filter(|e| e.task_id == id)
            .map(|e| e.phase)
            .collect()
    };
    let holder_phases = phases_of(holder_id);
    let waiter_phases = phases_of(waiter_id);
    assert_eq!(
        holder_phases
            .iter()
            .filter(|p| **p == LedgerPhase::Terminal)
            .count(),
        1,
        "持有者归还后一个终态: {holder_phases:?}"
    );
    assert!(
        waiter_phases.contains(&LedgerPhase::Wait),
        "等待者须记 wait: {waiter_phases:?}"
    );
    assert!(
        waiter_phases.contains(&LedgerPhase::Wake),
        "等待者被唤醒须记 wake: {waiter_phases:?}"
    );
    assert_eq!(
        waiter_phases
            .iter()
            .filter(|p| **p == LedgerPhase::Admit)
            .count(),
        1,
        "等待者只获准一次: {waiter_phases:?}"
    );
    let wait_idx = waiter_phases
        .iter()
        .position(|p| *p == LedgerPhase::Wait)
        .unwrap();
    let wake_idx = waiter_phases
        .iter()
        .position(|p| *p == LedgerPhase::Wake)
        .unwrap();
    let admit_idx = waiter_phases
        .iter()
        .position(|p| *p == LedgerPhase::Admit)
        .unwrap();
    assert!(
        wait_idx < wake_idx && wake_idx < admit_idx,
        "wait→wake→admit 有序"
    );
    assert!(
        events.iter().all(|e| !e.code.contains('/')),
        "账本事件不含路径"
    );
}

#[test]
fn ledger_links_admit_and_terminal_without_paths() {
    // C32-04：账本事件按任务身份回链，获准与终态成对，字段不含路径/私人内容。
    let svc = service();
    let permit = svc
        .admit_task(
            TaskClass::Delivery,
            "batch:1",
            Vec::new(),
            TaskPriority::Normal,
            Duration::from_secs(1),
        )
        .unwrap();
    let id = permit.id().get();
    drop(permit);
    let events = svc.ledger().events();
    let admits: Vec<_> = events
        .iter()
        .filter(|e| e.task_id == id && e.phase == LedgerPhase::Admit)
        .collect();
    let terminals: Vec<_> = events
        .iter()
        .filter(|e| e.task_id == id && e.phase == LedgerPhase::Terminal)
        .collect();
    assert_eq!(admits.len(), 1, "一次获准");
    assert_eq!(terminals.len(), 1, "一个唯一终态");
    assert_eq!(terminals[0].code, "completed");
    // 受控字段：没有斜杠路径，没有文件名样片段。
    let json = serde_json::to_string(&events).unwrap();
    assert!(!json.contains('/'));
    assert_eq!(svc.ledger().dropped(), 0);
}

#[test]
fn cancel_key_removes_queued_task_and_records_cancel() {
    // C32-02：按稳定 key 取消排队项，不启动重工作，账本记取消终态。
    let svc = Arc::new(service());
    let holder = svc
        .admit_task(
            TaskClass::Interactive,
            "hold",
            Vec::new(),
            TaskPriority::Normal,
            Duration::from_secs(1),
        )
        .unwrap();
    let s2 = Arc::clone(&svc);
    let queued = std::thread::spawn(move || {
        s2.admit_task(
            TaskClass::Interactive,
            "draft-key",
            Vec::new(),
            TaskPriority::Draft,
            Duration::from_secs(2),
        )
    });
    wait(30);
    assert!(
        svc.scheduler()
            .cancel_key(TaskClass::Interactive, "draft-key")
    );
    let result = queued.join().unwrap();
    assert_eq!(
        result.unwrap_err(),
        lumicraft_service::ServiceError::Cancelled("task")
    );
    let events = svc.ledger().events();
    assert!(
        events.iter().any(|e| e.phase == LedgerPhase::Cancel),
        "取消进入账本"
    );
    drop(holder);
}

#[test]
fn reservation_taken_by_task_does_not_double_count() {
    // C32-04：任务预留拆给实际分配点后账本不重复计费，最终归还到零。
    let budget = Arc::new(lumicraft_service::budget::ResourceBudget::new(
        BudgetConfig::default(),
    ));
    let scheduler = Arc::new(lumicraft_service::Scheduler::new(Arc::clone(&budget)));
    let mut permit = scheduler
        .admit(
            TaskClass::Delivery,
            "reserve",
            vec![(lumicraft_service::budget::BudgetKind::Work, 100)],
            TaskPriority::Normal,
            Duration::from_secs(1),
        )
        .unwrap();
    assert_eq!(budget.snapshot().work, 100);
    let lease = permit
        .take(lumicraft_service::budget::BudgetKind::Work, 40)
        .unwrap();
    assert_eq!(budget.snapshot().work, 100, "拆借不重复计费");
    drop(lease);
    assert_eq!(budget.snapshot().work, 60);
    drop(permit);
    assert_eq!(budget.snapshot().work, 0, "尾段回到零");
}
