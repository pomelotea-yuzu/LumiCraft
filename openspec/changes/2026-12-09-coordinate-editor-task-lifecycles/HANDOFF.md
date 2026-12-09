# C32 · 三类任务统一准入与生命周期 · 交接（2026-12-09）

状态：**实施中，未归档**。10 段本地提交均未 push，每段 `./scripts/check.sh` = `all gates: ok`。
本 Change 双审通过（A/B 两组放行），16 任务、4 判据 C32-01～04、一次 Release GUI 联跑。
**判据未全部取证完成，不勾选 T13/T14/T16、不归档、不代签 C23/C24。**

## 最新交接摘要（换对话只需读这一段）

- 已完成 T01–T12、T15 摘要；**未完成 T13（Release 构建）、T14（真机 GUI 联跑）、T16（归档）**。用户 2026-12-09 晚指示 T12 做完即停、更新本交接，故 T13/T14/T16 留待下次授权。
- 10 段提交：`3b4bc99` 准入/预算底座 → `ea9fbde` 诊断 → `fbdc189` 交互准入 → `46263c3` 三类准入 → `78a87ab` 发布记录 → `b3b4025` 出片核对 → `e846de3` 帧仲裁 → `c52c959` 定向测试 → `3337d2c` 判据摘要 → `f6d5d9a` 子进程中断验证。
- 关键决策：**正式入口准入只占工作位、不预留字节**。原因：C08 历史判据 `the_worst_case_working_set_is_leased_and_bounded` 断言 `peak_work` 精确等于 scratch 上界，Work 准入预留会抬高峰值、违反「不改历史判据」红线。字节级原子预留 API 已实现并有单测（`reserve`/`Reservation`/`wait_reserve`/`LeaseSource`/`render_with`/`working_for_with`），未在正式入口强制。
- 判据逐项证据与状态见 `implementation/01-judgement-summary.md`。自动化层充分（预算 10/10、调度 7/7、账本 3/3、帧仲裁 4/4、协调 5/5、发布 6/6 含两条子进程中断、前端 119/119），**仅真机腿（C32-01 三类同跑、C32-03 GUI 核对）未采**。
- 环境边界：当前沙箱 GUI 受限（FIX06 记录 `ps` 被拒、System Events 违例）。本机子进程 abort 可用，T12 两条发布临界点中断已用 `current_exe()` 子进程 + 环境变量钩子验证通过。
- 用户要求：不在对话里写思考过程，只给结论与进度；小段提交便于回归；不 push。

## 完成状态（按任务）

| 任务 | 状态 | 证据 |
| --- | --- | --- |
| T01 夹具/额度/证据 | 完成 | 真实夹具已确认（`datasets/person-samples/1CR59352.jpg`、proto-photos 多图组、各 RAW/TIFF/HEIC） |
| T02 共享派工与状态 | 完成 | `scheduler.rs` 7 单测 + `c32_coordination` 5 集成 |
| T03 阶段预留与租用 | 完成 | `budget.rs` 10 单测；字节 API 备而正式入口未强制（见决策） |
| T04 可串联诊断 | 完成 | `ledger.rs` 3 单测 + `c32_coordination::ledger_links_admit_and_terminal_without_paths` |
| T05 主画布/比较 | 完成 | `execute_preview`/`compare_frame` 的 `admit_task` 接线 |
| T06 传帧尾段 | 核心完成 | `frame_ledger.rs` 4 单测；同 key 不可覆盖/一次性 token/原子 ACK/到期隔离。前端按 key ACK 协议未变 |
| T07 离线分析 | 完成 | `request_person_candidates` 准入 + 失败回滚 in_flight |
| T08 交付准备/重试 | 完成 | `export_inner`/`execute_frozen` 准入 + 等待后二次查停止 |
| T09 发布记录 | 完成 | `publish_journal.rs` 5 单测 + 集成 3/3 |
| T10 只读核对/界面 | 完成 | `reconcile_publishes` + `prod_publish_reconcile` + 前端核对区 8/8 |
| T11 并发定向 | 完成（可控部分） | `c32_coordination` 5/5；外层超时→后移交腿未新增 |
| T12 进程中断 | 完成 | `c32_publish_journal::crash_after_intent_reopen_shows_settling_then_reviewable`、`crash_after_link_reopen_reconciles_to_published`：正式发布路径子进程 abort 两条临界点；`publish_journal` 用 PID 存活判定使崩溃后从「正在落定」转可核对 |
| T13 Release 构建 | **未做** | 待做，需登记构建身份 |
| T14 真机联跑 | **未做** | 沙箱 GUI 受限，预计 blocked |
| T15 门禁摘要 | 部分完成 | `implementation/01-judgement-summary.md` 已写；门禁每段绿 |
| T16 归档 | **未做** | 判据未全绿，不得归档 |

## 接手点

1. **T13/T14（下一步）**：按 C31 `artifacts/c31-verification/t14*/` 的 uiauto 脚本模板构建正式 `.app` 并做三类同跑真机联跑；`.app` 可构建（DMG 可能受 sandbox hdiutil 拦截，用 `diskutil image create from`，见 C14 记忆）。真机三类同跑若 GUI 不可用，如实记 blocked，不伪造进展。
2. **旧探针脱敏**：`trace.rs::detail` 与 production 日志入口仍可写自由文本；C32 新增账本全类型化，但「纳入证据链的原探针也改受控字段」未做。
3. **字节争用**：若 T14 显示默认额度下无真实争用，按提案 T01 登记受控限额并核对因果链，或在摘要中判 C32-01 实机腿证据不足。

## 红线与纪律

- 不 push、不打 tag；提交只带源码/文档/配置。
- 未测/受阻不得写成 pass；不放宽边界冒充通过。
- 不代签 C23/C24；C24 首版同包放行另行授权。
- 不在对话里写思考过程。
