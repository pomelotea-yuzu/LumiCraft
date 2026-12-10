# C32 · 三类任务统一准入与生命周期 · 交接（2026-12-10 · 已归档）

状态：**已归档**，T01–T16 全部完成。17 段本地提交均未 push，最新提交 `83631f3`；全量门禁 `artifacts/c32-verification/check-final.log` = `all gates: ok`。
本 Change 双审通过（A/B 两组放行），4 判据 C32-01～04 的核心项均有自动化 + 正式 Release 真机证据。增量已并入 [macos-image-pipeline](../../../specs/macos-image-pipeline/spec.md)（+3 Requirement）与 [export-workflow](../../../specs/export-workflow/spec.md)（+1 Requirement）。

## 交付摘要

- **共享准入**：交互渲染、正式交付、后台分析三类各有独立有界工作位，共享同一 `ResourceBudget` 账本；`Scheduler::admit` 按身份排队、同类 Latest 合并、准确帧优先、有界等待与容量代次，取消与归还按唯一身份仲裁。
- **资源与诊断**：原子分项预留／拆借／等待 API 齐备；正式入口不预留字节（守 C08 `peak_work`），分配前计费与最后持有退租沿用 C31。有界任务账本记 queue/wait/wake/admit/take/release/terminal，全受控字段、带丢弃与缺段标记；等待／唤醒按任务身份回链。
- **发布交界**：两条出片路径写本机意图／回执，进程中断后按 PID 存活判定从「正在落定」转只读核对；出片面板打开即列未闭环项，仅对可证待核对项开放显式核对，不写目标、不恢复队列。
- **真机证据**：从 `83631f3` 构建的正式 `.app`（SHA256 `c6918c7e2784ded3…`）跑两轮，见下方证据索引。

## 证据索引（本机 `artifacts/`，不入库）

- 构建身份：`artifacts/c32-verification/t13/build-identity.json`、`build.log`。
- 主轮：`artifacts/c32-verification/t14/gui.json` 28/28；`live-diag.json`、`live-ledger.json`、`live-contention-trace.json`、截图。
- 批导轮：`artifacts/c32-verification/t14/gui-batch.json` 18/18；`batch-diag.json`、`batch-ledger.json`、`batch-contention-trace.json`、截图。
- 脚本：`artifacts/c32-verification/t14/c32_t14.py`、`c32_t14_batch.py`；门禁：`artifacts/c32-verification/check-final.log`。
- 判据逐项：`implementation/01-judgement-summary.md`；T13/T14 细节：`implementation/02-t13-t14-release-gui.md`。

## C32-01 实机等待链说明

上层业务入口各自先于协调层仲裁（交付单活批位、分析唯一在途票、前端预览串行），GUI 手势里 scheduler 等待窗口不可稳定取证。按 T01 口径，在正式 app 同一进程、同一账本上用真实 `admit_task` 跑一次受控工作位争用并回读链：`queue→wait→wake→admit→terminal`（等待者）与 `queue→admit→terminal`（持有者），`waitOrderedBeforeAdmit=true`、`privateFree=true`、无缺段。命令受 `LUMICRAFT_C32_TRACE=1` 门控，默认路径不可达；不模拟供应者、不改成像／写档、不预留字节。自动化侧 `c32_coordination::waiting_chain_is_recorded_with_one_task_identity` 用真实服务复现同一链。

## 归档时如实保留的边界（不是 pass，不代签）

- T11 外层超时→后移交→始终不应答、同 key 重复 ACK 补发的进程级定点未新增；复用 C31/FIX06 既有证据，本轮未改传输／隔离契约。
- 字节级 `reserve`／`wait_reserve` API 已备并有单测，但正式入口不强制预留（守 C08）；实机等待链为工作位争用，非字节争用。
- C32-04 未逐项核一条短峰→驱逐→尾段完整链；`trace.rs::detail` 与 production 自由文本入口未收紧（新增账本全类型化、等待链 `privateFree=true`）。已入台账 [Q-015](../../../../docs/engineering/quality-backlog.md)（纯补验）与 [Q-014](../../../../docs/engineering/quality-backlog.md)（探针接口受控；当前写入 `log_label` 不含路径，无泄露证据），均 `待确认`。
- 不代签 C23（真实负载性能阈值／RAW 曝光预算）与 C24（首版同包放行）；C28 分析准入复用接口另行验收——这些是各自范围，不另立 Q。

## 接手点

- C23 可复用本 Change 的账本边界与受控争用取证口径，收口真实负载性能与 FIX06 的 RAW 曝光预算问题。
- C24 用本 Change 的正式 app 证据与发布交界核对场景，不替代安装包放行与既有出片失败 GUI 腿。
- C28 复用 `admit_task` 与 `TaskClass::Analysis` 准入接线交付辅助选片。
