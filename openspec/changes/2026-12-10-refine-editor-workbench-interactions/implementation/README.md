# UI04 · 实施记录（2026-12-10）

## 源码身份

- 上游 FIX07 基线：`1c32cde`（独立提交，未 push）。
- UI04 实现提交：`a2de64d`、`7a3190c`、`58c9d14`（未 push）。
- 真机最终包：`artifacts/ui04-verification/release/LumiCraft.app`，二进制 SHA-256 `057f2128b1322967b7c398537b87b0a62f00a89388226d175ea84f892fd3f2b9`，构建身份见同目录 `build-identity.json`。

## 按任务结果

- **T01 · completed。** FIX07 已独立入库为 `1c32cde`；复用 FIX07 的 AX/CG 输入、几何校准、定向 SQLite 注障与只读读库部件；真机脚本在 `artifacts/ui04-verification/gui/ui04_gui.py`。
- **T02 · completed。** `production.html` 增加 `#panel [hidden] { display:none !important }`，覆盖嵌套 `fieldset.tool-group` 与 `#panel-style` 的显式 display；`#save-slot`／`#save-retry` 落到状态栏。
- **T03 · completed。** `setTool()` 记录/恢复共享容器 `#panel.scrollTop`，专用栏从顶端进入；被隐藏焦点交还可见工具页签，已有导航焦点不抢。几何诊断只读投影带出 `panelTools`／`panelScrollTop`。
- **T04 · completed。** `prod_edit_status` 增加 `saveRetry` 投影：状态、修订、稳定码、激活、同目标待办／在途和一次性 token；凭据不含路径或文档。
- **T05 · completed。** 服务新增 `retry_save_exact(token, activation)`，在会话锁内核对激活、离页冻结、默认方案别名与失败任务归属后派单；旧 `prod_save_retry` 与原兜底语义保留，两个入口共用同目标去重。
- **T06 · completed。** 状态栏按钮由统一保存投影驱动；`save_status.js` 串行刷新、作废迟到/跨激活回包、派单不写终态；离页区在就地命令未回执时不再发第二条写入。
- **T07 · completed。** `apps/desktop/src/save_status.test.js` 6/6；`crates/lumicraft-service/tests/ui04_retry.rs` 6/6；保留 `save.rs`、`edit_session.rs` 的既有回归。
- **T08 · partial / blocked。** 见下节。
- **T09 · completed。** `./scripts/check.sh` 全绿；最终一次门禁输出见 `artifacts/ui04-verification/check-final.log`（Node 135/135）。门禁用源码身份即上方实现提交。
- **T10 · not started。** T08 未达判据，未合并增量规范、未移动 Change、未更新索引。

## 真机证据与受阻项

最终脚本：`artifacts/ui04-verification/gui/ui04_gui.py`；最后一次运行：`artifacts/ui04-verification/gui/run-final.log`，原始报告目录 `artifacts/ui04-verification/gui/mix-finish-ig3p9en4/`。

- **UI04-01 · passed（同包前段）。** 1280×800 与 960×640 两个内容区下，裁剪右栏只有构图控件；局部/修补各自只显示所属控件；调整/风格互斥；焦点巡查后以真实键盘 Shift+Tab + Return 激活「返回调整」，右栏回到全图栏，滚动 456→456 精确恢复。证据：`report.json` 的 `ui04-01`、`crop-1280.png`、`failure.png`（失败发生在后段，前段证据已写入报告）。
- **UI04-02 · blocked（真机键盘子项）。** 前段已做到：用真实指针移动裁框得到 `rB`，状态显示 `保存失败 r4 · service.archive.write_failed`，独立读库仍为 `r3`，失败按钮可见。后段无法稳定命中并激活状态栏「重试保存」：WebView AX 只把焦点暴露成 `AXScrollArea`，Tab 停点不可读；真实 Tab/Return 巡查会误触工具与导出/离页，鼠标与 AXPress 也未触发按钮处理器（诊断文案「已重新提交保存」未出现）。因此**未取得**就地重试落盘 `rB`、冷开回显与「不切图/不换方案/不导出」的真机证据。服务侧严格接纳与原失败快照重排由 `ui04_retry.rs` 覆盖，但不能替代真机判据。
- **UI04-03／04 · passed（定向自动化）。** `ui04_retry.rs` 6/6 与 `save_status.test.js` 6/6 覆盖重复触发、陈旧目标、跨激活、默认方案别名、离页冻结和同目标去重；旧离页场景继续由既有回归覆盖。

## 停点与接手

按提案「预算与停点」，这里不把截图、模拟成功或重存当前值冒充 UI04-02 通过，也不代签 C23/C24。若继续，优先查状态栏按钮在真实 WebView 中的命中路径（焦点链与坐标映射），再补一次同包冷开；不要把这段归类为已完成。
