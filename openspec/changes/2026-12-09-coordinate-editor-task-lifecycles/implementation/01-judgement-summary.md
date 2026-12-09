# C32 · 实施摘要 · 判据对照与边界（T15，2026-12-09）

工作树：`main`，10 段本地提交均未 push，每段 `./scripts/check.sh` = `all gates: ok`。
提交序：`3b4bc99` 底座 → `ea9fbde` 诊断 → `fbdc189` 交互准入 → `46263c3` 三类准入 → `78a87ab` 发布记录 → `b3b4025` 出片核对 → `e846de3` 帧仲裁 → `c52c959` 定向测试 → `3337d2c` 摘要 → `f6d5d9a` 子进程中断。

## 重要实现决策（影响判据读法）

- **准入只占工作位，不预留字节**：`admit_task` 的 demand 为空。工作图/帧/编码的分配前计费与最后持有退租仍由 C31 既有租约负责。原因：C08 历史判据 `c08_budget::the_worst_case_working_set_is_leased_and_bounded` 断言 `peak_work` 精确等于 scratch 上界，Work 准入预留会抬高峰值，违反「不改历史判据」红线。字节级原子预留 API（`reserve`/`Reservation`/`wait_reserve`/`LeaseSource`/`render_with`/`working_for_with`）已实现并有单测，供需要字节争用的路径启用，未在正式入口强制。
- **发布记录是本机事实记录，不恢复队列**：`publish-journal/` 写意图/终态，进程中断后只读核对；不承诺断电、不重建任务。
- **帧 token 不改前端协议**：同 key 不可覆盖、一次性 token、原子 ACK/到期隔离都在服务侧；前端仍按 key ACK。

## C32-01 · 三类工作在共享预算下均可推进

| 判据 | 证据 | 状态 |
| --- | --- | --- |
| 三类独立有界工作位、互不挤占 | `c32_coordination::three_classes_have_independent_bounded_worker_slots` | pass |
| 等待者在持有者归还后获准、容量代次推进 | `c32_coordination::waiting_task_is_admitted_after_holder_releases_without_lost_wakeup`；`scheduler::contending_task_waits_then_proceeds_after_holder_releases` | pass |
| 准确帧优先于草稿、同键 Latest 合并 | `scheduler::accurate_priority_is_served_before_draft`、`latest_key_replaces_pending_draft` | pass |
| 正式入口（预览/比较/分析/交付）在重工作前准入 | `preview_flow::execute_preview`、`compare_flow::compare_frame`、`person::request_person_candidates`、`export_exec::{export_inner,execute_frozen}` 的 `admit_task` 调用点 | pass（代码接线） |
| 同批三类真实 GUI 同跑、各自有效进展 | 无——本环境沙箱 GUI 受限（FIX06：`ps` 被拒、System Events 违例）；未采真机轨迹 | untested（T14 未做） |
| 真实负载额度下因果链（等待→让出→获准→完成） | 自动化层由上述 2 项证明；实机腿未采 | 自动化 pass；实机 untested |

## C32-02 · 取消、结果提交与退租按原身份仲裁

| 判据 | 证据 | 状态 |
| --- | --- | --- |
| 按 key 取消排队项、不启动重工作、账本记取消 | `c32_coordination::cancel_key_removes_queued_task_and_records_cancel`；`scheduler::cancel_key_removes_queued_task_without_starting_work` | pass |
| 同 key 不可覆盖、一次性 token、ACK 幂等、到期只列一次 | `frame_ledger` 4 单测；`frame_accounting::frame_lease_rehold_releases_previous_lease` | pass |
| 到期隔离本实例、不早退租、错 key 不误退 | `expire_stale_frames` + `frame_ledger::expire_lists_pending_once_and_not_acked`；C31 进程级三腿证据复用（本轮未改退租语义） | pass（单元）；进程级复用既有 |
| 分析准入失败回滚 in_flight 票 | `person::request_person_candidates` 的 admit 失败分支 `analysis.finish(Err)` | pass（代码+定向） |
| 外层先超时→后移交→始终不应答腿 | 未新增定点自动化；原 FIX06 `frame_ack.test.js` 覆盖请求级超时 | untested（T11 未覆盖该腿） |

## C32-03 · 冻结交付与发布交界核对

| 判据 | 证据 | 状态 |
| --- | --- | --- |
| 正式发布写意图、结案、正常出片无待核对 | `c32_publish_journal::formal_export_settles_publish_record_and_leaves_nothing_unsettled` | pass |
| 待核对跨重开只读可见、核对不改目标、幂等补回执 | `c32_publish_journal::unsettled_intent_survives_reopen_and_is_read_only` | pass |
| 在途发布者只显示「正在落定」、退出后才开放核对 | `publish_journal::in_flight_blocks_settlement_until_publisher_exits`；`reconcile_publishes` 的 `in_flight` 分支 | pass |
| 目标内容不符/缺失不可证 | `publish_journal::verify_target_requires_matching_content_and_regular_file` | pass |
| 工作区单写所有权：重开需先 close_archive | `c32_publish_journal` 集成测试中 `Archive(Busy)` 反例（先 close 才重开） | pass |
| 发布者进程中断（链接前/链接后回执前）子进程验证 | `c32_publish_journal::crash_after_intent_reopen_shows_settling_then_reviewable`、`crash_after_link_reopen_reconciles_to_published`：正式发布路径子进程 abort 两条临界点，`publish_journal` 按 PID 存活判定使崩溃后转可核对 | pass |
| 发布交界 GUI 状态显示/显式核对 | `export_controller.test.js::C32 发布核对区按状态显示...` 8/8；`prod_publish_reconcile` 命令 | pass（单测）；真 GUI untested |

## C32-04 · 账本与诊断可复核、不泄漏私人内容

| 判据 | 证据 | 状态 |
| --- | --- | --- |
| 账本事件按任务身份回链，获准/终态成对 | `c32_coordination::ledger_links_admit_and_terminal_without_paths` | pass |
| 事件字段受控、无路径/私人内容、无丢段 | 同上 `serde_json` 断言无 `/`；`ledger::events_are_monotonic_and_bounded_with_drop_count`、`gap_is_detectable_only_when_dropped` | pass |
| 原子预留全成/全不成、同类合并、预留拆借不重复计费 | `budget::reserve_is_atomic_across_kinds`、`reserve_merges_same_kind_before_check`、`reservation_take_does_not_double_count`；`c32_coordination::reservation_taken_by_task_does_not_double_count` | pass |
| 有界等待无丢唤醒、容量代次 | `budget::wait_reserve_wakes_on_release_without_lost_wakeup`、`wait_reserve_times_out_when_no_release` | pass |
| 同轨迹短峰/驱逐/尾段逐项核对 | 账本事件提供 seq/占用/峰值/代次，但**未采一条完整同轨迹证据逐项核** | 部分（能力具备，未成链） |
| 旧关联探针自由文本脱敏 | 本轮未改 trace/production 自由 `detail` 入口；新增账本全类型化 | 部分（旧入口未收紧） |

## 未完成任务与边界（如实保留）

- **T13 正式 Release 构建 / T14 真机 GUI 联跑**：未做（用户指示 T12 后停）。当前沙箱 GUI 受限；C32-01 真机腿（三类同跑各自进展）与 C32-03 真 GUI 核对均无证据。
- **T11 部分腿**：外层超时→后移交→始终不应答、同 key 重复 ACK 补发的进程级定点未新增（复用 C31/FIX06 既有证据，本轮未改其退租语义）。
- **字节级争用的正式入口贯穿**：API 已备，因 C08 历史判据未在正式入口启用；若 T14 实机显示默认额度下无真实字节争用，需按提案 T01 登记受控额度或判据不足。
- **旧探针脱敏**：`trace.rs` 的 `detail` 与 production 日志入口仍可写自由文本；C32 新增账本已脱敏，但「纳入 C32 证据链的原探针也改受控字段」未做。

因此 C32-01～04 **未全部取证完成**（仅真机腿缺证），按红线不勾选 T13/T14/T16、不归档、不代签 C23/C24。已完成的 10 段均为可回归的独立提交。
