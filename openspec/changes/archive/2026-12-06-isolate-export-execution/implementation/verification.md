# FIX03 · 实施与验收记录

2026-12-06。T01–T04 完成；基线提交 `326f6a6`。四条判据 FIX03-01～04 均有同构建自动化或静态调用链证据。本轮只搬实现，不改公开接口、接纳调度、输出行为与历史未测状态。

## 判据逐项

| 判据 | 结果 | 命令与证据 |
| --- | --- | --- |
| FIX03-01 旧单张和冻结批项正常读回 | `pass` | `cargo test -p lumicraft-service --test fix03_export_exec`（2 条）：旧单张 Full、冻结 Original、冻结 Fit2048 各 PNG/JPEG 六格。夹具非对称、含平坦色块与半透明边，2100×1400 的 Fit2048 实缩；参考由同构建同快照独立编译并执行共享计划得到，核对实际执行的计划身份（单张用 `ExportResult.plan_id`）。PNG RGBA8 逐通道一致；JPEG 检查尺寸、可读 `ICC_PROFILE`、平坦块每通道绝对差 ≤5，不套 PNG 逐像素或压缩字节。批项 UI 回执不带 `plan_id`，按审阅要求不改协议，以独立读回证明走同一计划。 |
| FIX03-02 取消、错误和目标冲突不破坏文件 | `pass` | `cargo test -p lumicraft-service --lib fix03_tests`（3 条，仅测试构建探针、有 10 s 上界、锁外 condvar 握手）：单张发布前取消记 `Pending`、执行返回 `Cancelled`、无成片；冻结票在末次取消检查前观察停止记 `Cancelled`、无成片；发布成功后停止仍记 `Published`。`cargo test -p lumicraft-service --test c08_budget --test c11_export_workflow --test exit_export_injection` 覆盖领取前 `NotRun`、写盘/空间故障、目标冲突与临时文件清理；发布截止仍是 `Staged` 成功硬链接，未新增生产取消点。探针只在 `#[cfg(test)]` 安装，`RetryBeforeTake` 位于既有领取重试前。 |
| FIX03-03 冻结内容不被后续会话或重试替换 | `pass` | 复用 `cargo test -p lumicraft-service --test export_acceptance accepted_a_survives...`、 `--test c11_export_workflow frozen_snapshots_survive...` 与 `--test br02_external_inputs retries_keep_the_original_frozen_inputs`：单张接纳后编辑/切图仍用原确认快照并重验原片；批项冻结后改勾选/同路径换源明确失败；在办重试由同一驱动复用活票、不重新定位候选，终态重试按原引用重验、重取、重租，异内容拒绝、等价表示恢复且原回执不变。静态核对 `export_exec.rs` 的 `compile(Full)` 与 `compile_with_inputs` 两条路径都不读实时编辑。局限：在办重试的定点握手点已加，但其专用驱动依赖 BR02 的外部输入支架（位于集成测试目录），本轮未另写重复用例；相位证据仍以 BR02 既有交错为准。 |
| FIX03-04 BR03 分析不进入正式出片 | `pass` | `cargo test -p lumicraft-service --lib br03_04_legacy_local_path_stays_analysis_free` 证明手工局部确认／预览不带分析；`--test edit_session local_regions_survive_reopen_with_breaks_and_continue_editing` 证明存档重开／续编；FIX03-01 的两路实际出片与静态调用链核对：`export_exec.rs` 仅出现 `RenderPlan::compile` 与 `compile_with_inputs`，`export_exec.rs`／`batch_export.rs` 均无 `analysis`／`compile_with_analysis` 引用，正式入口不经过 `lib.rs` 的带分析 `render` 分支。不把 BR03 单测写成已执行导出。 |

## 门禁

- 基线 `326f6a6` 的 `cargo test -p lumicraft-core -p lumicraft-service` 全绿；迁移后 `./scripts/check.sh` 全绿（含 node 93/93）。
- 新增自动化：`tests/fix03_export_exec.rs`（2 条默认格式覆盖）与 `src/fix03_tests.rs`（3 条有界相位），全部通过，无 `ignore`。
- 非测试代码变更只涉及 `crates/lumicraft-service/src/lib.rs`、新模块 `export_exec.rs`、仅测试模块 `export_probe.rs`／`fix03_tests.rs`，以及 `batch_export.rs` 中一处 `#[cfg(test)]` 探针调用。

## 接缝位置

- 出片执行集中到 `crates/lumicraft-service/src/export_exec.rs`：`run_export`／`export_inner`（旧单张）、`execute_frozen`（C11 冻结票，含 C11 Current 单项）与分带、透明判定、PNG/JPEG 写出、取消检查等专用辅助。
- 留在 `lib.rs`：`submit_export`、`export_busy`、`export_cancel_handle`、`cancel_export`、`render`、`lease_source_scratch`、`working_for`；`export.rs` 的 `ExportGate` 与 `batch_export.rs` 的接纳/停止/重试/结果登记保持原位。
- 相位探针仅在 `#[cfg(test)]` 构建存在：`export_probe.rs` 的 `ExportProbe` 和 `EditorService::install_export_probe_for_test`。

## 边界与限制

- 未合并两条出片编排，未抽象通用任务框架，未改参数、算法、颜色、编码规格、预算额度、错误码或安全发布实现；公开方法、类型路径与 `pub use` 不变。
- 相位截止仍是 `Staged` 成功硬链接，不承诺“stop 早于 link 就必然取消”；领取后重置标志与末次检查至发布的窗口保持。
- 不补 BR03 留给 C14／C18 的分析结果持久化与带蒙版出片；不改历史 GUI、RAW、发布候选的未测状态。
