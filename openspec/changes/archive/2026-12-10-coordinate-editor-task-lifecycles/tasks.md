# C32 · 实施任务（16 项）

独立双审通过；任务状态按 2026-12-10 的实际取证更新。判据原文只在[成像增量](specs/macos-image-pipeline/spec.md)与[出片增量](specs/export-workflow/spec.md)中，勾选不代表代签 C23/C24。[设计](design.md)解释实现决策。

## 前置与共用底座

- [x] **T01 · 锁定共用输入、额度与证据引用。** 真实夹具已确认；按 T01 口径在正式 app 同一账本上用真实 admit_task 跑受控工作位争用取证，不虚构字节限额、不改 C08 peak_work 判据。见 `implementation/02`。
- [x] **T02 · 实现共享派工和状态。** `scheduler.rs` 7 单测 + `c32_coordination` 5 集成；队列/工作位/优先级/取消/代次均有界。
- [x] **T03 · 接阶段预留及真实租用。** `budget.rs` 10 单测；原子预留 API 已备，正式入口按 C08 历史判据只占工作位、不预留字节。
- [x] **T04 · 建立可串联诊断。** `ledger.rs` 3 单测；诊断快照带 1024 条有界任务账本、丢弃与缺段标记；等待／唤醒按任务身份入账，真机同轮账本见 `implementation/02`。原自由文本探针脱敏保留为边界。

## 接正式入口和持久发布

- [x] **T05 · 接主画布与比较。** `execute_preview`/`compare_frame` 的 `admit_task` 接线，真 GUI 100% 平移与前后比较见 T14。
- [x] **T06 · 接传帧尾段。** `frame_ledger.rs` 4 单测；同 key 不可覆盖、一次性 token、原子 ACK/到期隔离，前端协议未变。
- [x] **T07 · 接离线分析。** 真实离线单人检测经分析队列准入，失败回滚 in_flight；真 GUI 交付唯一候选见 T14。
- [x] **T08 · 接交付准备、单张、批项及重试。** 正式单张与整组批导出片接线；真 GUI 双图整组批导两张成片独立读回。
- [x] **T09 · 接最小发布记录。** `publish_journal.rs` 5 单测 + 集成 3/3 + 两条子进程中断；意图/回执与 PID 存活判定可核对。
- [x] **T10 · 接只读核对及界面状态。** 出片面板打开即只读核对（无旧批也可见），控制器单测 9/9；真 GUI 显示待核对、开放显式核对且不误结案。

## 必要验证与交付

- [x] **T11 · 一组并发与租约定向自动化。** `c32_coordination` 6/6（含等待链同身份回链）与 scheduler 7/7、预算单测；外层超时→后移交→始终不应答腿复用 C31/FIX06 既有证据，未改传输／隔离契约。
- [x] **T12 · 一组冻结出片与进程中断验证。** `c32_publish_journal.rs` 两条正式路径子进程中断通过；未核对隔离数据已在 T14 复用并留出原始证据。
- [x] **T13 · 一个可追溯的正式配置 Release 构建。** `551cbd0` 洁净工作树构建 `.app`，身份 `artifacts/c32-verification/t13/build-identity.json`，二进制 SHA256 `6816b68f0b070d76…`；不是 C24 安装包。
- [x] **T14 · 一次实机联跑。** 最终构建 `gui.json` 28/28、`gui-batch.json` 18/18；三类同跑、双图批导、分析候选、准确帧、发布核对与同身份等待链均有原始证据，见 `implementation/02`。
- [x] **T15 · 门禁与简短证据摘要。** `artifacts/c32-verification/check-final.log` = `all gates: ok`；判据对照 `implementation/01-judgement-summary.md`，真机证据 `implementation/02-t13-t14-release-gui.md`。
- [x] **T16 · 交付与归档。** 两个增量已并入主规范，Change 归档；4 判据核心有证据，边界项（T11 部分腿、字节争用正式入口、旧探针脱敏、短峰逐项）如实保留不冒充通过。可启动正式 app 见 `implementation/02`，门禁 `all gates: ok`。C24 首版同包放行另行授权。
