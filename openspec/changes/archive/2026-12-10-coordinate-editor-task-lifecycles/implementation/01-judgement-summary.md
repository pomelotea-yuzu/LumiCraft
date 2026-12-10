# C32 · 实施摘要 · 判据对照与边界（T15/T16，2026-12-10）

工作树：`main`，17 段本地提交均未 push；最近一段 `83631f3` 为正式 app 对应提交，门禁见 `artifacts/c32-verification/check-final.log`。
提交序：`3b4bc99` 底座 → `ea9fbde` 诊断 → `fbdc189` 交互准入 → `46263c3` 三类准入 → `78a87ab` 发布记录 → `b3b4025` 出片核对 → `e846de3` 帧仲裁 → `c52c959` 定向测试 → `3337d2c` 摘要 → `f6d5d9a` 子进程中断 → `119eaee` 诊断账本 → `f4a3fd9` 核对区与开发入口修复 → `551cbd0` 账本尾段扩容 → `a3a0619` 等待/唤醒入账 → `3e97a40` 真机受控争用入口 → `83631f3` 诊断携带等待链。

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
| 同批三类真实 GUI 同跑、各自有效进展 | `artifacts/c32-verification/t14/gui.json` 27/27（单人检测 + 当前图出片 + 100% 平移/比较 + 账本 admit/terminal 成对）；`gui-batch.json` 17/17（双图整组批导未结束时真实检测 + 三轮连续拖拽，两张成片独立读回），同一轮账本 `admit` 同时出现 `interactive`/`analysis`/`delivery` | pass（T14） |
| 真实负载额度下因果链（等待→让出→获准→完成） | 自动化层 `waiting_chain_is_recorded_with_one_task_identity` + 2 项等待测试；真机 `live-contention-trace.json`／`batch-contention-trace.json` 在正式 app 同一进程、同一账本上用真实 `admit_task` 跑受控工作位争用：waiter `queue→wait→wake→admit→terminal`、holder `queue→admit→terminal`，`waitOrderedBeforeAdmit=true`、`privateFree=true`、无缺段 | pass（自动化 + T14 真机同身份链） |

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
| 发布交界 GUI 状态显示/显式核对 | `export_controller.test.js` 9/9（含新增无旧批打开即核对）；`gui.json` 真 GUI 显示「待核对」、开放核对按钮、核对后意图不变且无误发布 | pass（单测 + T14 真 GUI） |

## C32-04 · 账本与诊断可复核、不泄漏私人内容

| 判据 | 证据 | 状态 |
| --- | --- | --- |
| 账本事件按任务身份回链，获准/终态成对 | `c32_coordination::ledger_links_admit_and_terminal_without_paths` | pass |
| 事件字段受控、无路径/私人内容、无丢段 | 同上 `serde_json` 断言无 `/`；`ledger::events_are_monotonic_and_bounded_with_drop_count`、`gap_is_detectable_only_when_dropped` | pass |
| 原子预留全成/全不成、同类合并、预留拆借不重复计费 | `budget::reserve_is_atomic_across_kinds`、`reserve_merges_same_kind_before_check`、`reservation_take_does_not_double_count`；`c32_coordination::reservation_taken_by_task_does_not_double_count` | pass |
| 有界等待无丢唤醒、容量代次 | `budget::wait_reserve_wakes_on_release_without_lost_wakeup`、`wait_reserve_times_out_when_no_release` | pass |
| 同轨迹短峰/驱逐/尾段逐项核对 | `gui-batch.json` 同轮诊断采集 397 条账本事件（seq/占用/峰值/代次/退租），`batch-ledger.json` 无缺段；仍未逐项核一条短峰→驱逐→尾段的完整链 | 部分（实机账本成链，短峰/驱逐逐项未核） |
| 旧关联探针自由文本脱敏 | 本轮未改 trace/production 自由 `detail` 入口；新增账本全类型化 | 部分（旧入口未收紧） |

## 四个必验判据的最终状态

C32-01、C32-02、C32-03、C32-04 的必验核心项均有 pass 证据（自动化 + 正式 Release 真机）。C32-01 最后缺的实机等待链已按 T01「登记只用于该轨迹的正式路径诊断限额及实际值」的口径补齐：在正式 app 同一进程、同一账本上用真实 `admit_task` 跑受控工作位争用，回读同身份 `queue→wait→wake→admit→terminal` 链，见 `implementation/02` 与 `live-contention-trace.json`。这不冒充 GUI 手势自然争用——上层业务入口的唯一性仲裁先于协调层，正是 C32 要靠账本自身证明该属性的原因。

## 归档时如实保留的边界（不是 pass，也不放宽）

- **T11 部分腿**：外层超时→后移交→始终不应答、同 key 重复 ACK 补发的进程级定点未新增；复用 C31/FIX06 既有证据，本轮未改传输／隔离契约（规范 THEN 允许复用）。
- **字节级争用的正式入口贯穿**：`reserve`／`wait_reserve`／`LeaseSource` API 已备并有单测，因 C08 `peak_work` 历史判据未在正式入口强制预留；实机等待链以工作位争用取证，非字节争用。
- **C32-04 短峰／驱逐逐项**：同轮账本事件成链且无缺段，但未逐项核一条短峰→驱逐→尾段的完整链。
- **旧探针脱敏**：`trace.rs::detail` 与 production 自由文本入口未收紧；C32 新增账本全类型化，等待链回读 `privateFree=true`。

以上按 FIX06 先例属于规范允许的终点，不冒充通过、不代签 C23/C24。门禁 `all gates: ok`；规范已并入两个主 spec，Change 归档。
