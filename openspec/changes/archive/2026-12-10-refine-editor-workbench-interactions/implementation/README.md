# UI04 · 实施与验收（2026-12-10）

**T01～T10 完成，UI04-01～04 均 `pass`，最终门禁全绿。** 上游基线 `1c32cde`；生产实现 `a2de64d`、`7a3190c`、`58c9d14`，最终收尾 `a90fcb9`。收尾统一保存投影及新旧入口去重，丢弃「留下」后的旧离页回包，默认方案别名由同次保存的实际提交行证明；未变更事务、成像或导出路径。

唯一已验本机 Release：`artifacts/ui04-verification/release-final/LumiCraft.app`（双击或 `open artifacts/ui04-verification/release-final/LumiCraft.app` 从正式入口启动）。对应生产源码 `a90fcb94d2c87f2d297096a4be1860018adf06ad`，二进制 SHA-256 `b590b3fe92a5d8a7dc9d539e608ae43e378c869365ba7d1458c66dc81d6981eb`；同目录 `build-identity.json` 与 `build.log` 记录构建。它是本机验收包，不是 C24 正式交付包。

## 按判据结账

GUI 证据在 `artifacts/ui04-verification/gui/`，最终同包链 `mix-finish-5n9uemz4/report.json` 和 `run-final-closure.log`（`ui04_resume.py`）。

| 判据 | 结果 → 证据 |
| --- | --- |
| UI04-01 | `pass` → 同包 1280×800／960×640 实际内容区、工具隔离、调整／风格互斥、展开／滚动接续；同包 `mix-finish-wr9upozr/report.json` 和 `run-final-focus.log` 补真实 Tab／Shift+Tab 焦点环、Return 后焦点回顶栏「调整」及同一裁框／修订不变，不重复写故障或冷开。 |
| UI04-02 | `pass` → 同一窄窗、同一原片及方案：裁框从 `(240,145)` 移到 `(300,169)`，UI 报 `r4` 失败时独立读库仍是 `r3`。先撤定向写故障，再用 Shift+Tab 获得按钮可见焦点、Return 激活。独立读库命中原 `r4`，整份文档仅裁框位置变化；同图、方案和工具不变，无选图／离页动作或导出任务。新 PID 从原生面板打开确切路径，核对活动照片、方案、`r4` 令牌和可见裁框四边；原片摘要不变。见同包报告的 `rBFailed`、`retryKeyFocus`、`rBRetried`、`rBCold` 及对应截图。 |
| UI04-03 | `pass` → `crates/lumicraft-service/tests/ui04_retry.rs`、`apps/desktop/src/save_status.test.js` 在最终门禁通过；覆盖有效失败、重复／陈旧凭据、跨激活、默认方案别名与迟到回包。原快照回归同时核对上下文失效及重试均不改变确认修订、内容或撤销／重做深度。 |
| UI04-04 | `pass` → `save_status.test.js` 扣住已发派单／旧离页回包；`save::tests::leave_waits_for_the_exact_retry_in_queue_and_after_worker_take` 检查待办、取件后不重复派单、再失败换凭据及封档。离页冻结／留下和既有等待／明确放弃用例随门禁通过。 |

最终门禁：`CARGO_NET_OFFLINE=true ./scripts/check.sh` → `artifacts/ui04-verification/check-a90fcb9.log`（Rust 格式、Clippy、测试，Node **138/138**，仓库洁净度）。只用最终生产提交补验 UI04；未重复 FIX07、UI01、C26 的历史实机矩阵。

上一轮 `run-final.log` 的脚本在撤掉写故障前已触发重试，且 WebView AX 只暴露通用焦点；不据此判定产品按钮失效。本轮按键由真实事件触发，截图只确认焦点环和覆盖位置，落盘和冷开分别由独立读库、实际绘制身份与新进程回显证明。Q-004 的出片发布失败及原票换目录恢复仍归 C24-03；不代签 C23／C24。
