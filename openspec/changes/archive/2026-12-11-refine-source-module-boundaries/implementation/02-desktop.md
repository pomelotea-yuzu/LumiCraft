# T02 · 桌面批

## 结果

- `production.html` 的 599 行内联样式迁到 `production.css`，DOM 结构与全部 ID 不变；脚本入口仍是 `production.js`。
- 新建四个按职责持有的控制器：`leave_controller.js`（离页意图、代次与轮询计时器）、`task_controller.js`（任务区投影与换目录重试）、`workspace_view.js`（照片栏/网格与有界缩略图）、`overlay_renderer.js`（已画帧上的覆盖层绘制）；`frame_delivery.js` 承接二进制帧解码、画布取尺、帧摘要与 FIX07 受限取证。
- 页面只装配与路由，不再持有 `exitIntent/leavePoll/thumbCache/taskGeneration/fix07Probe` 等专属状态；帧 ACK 死线、手势顺序、IPC 命令与焦点回收路径未改。

## 判据与证据

- SC-01（桌面）：同一 Release 真 GUI 16/16，日志 `artifacts/refactor-verification/gui/desktop-gui.log`，原始记录 `artifacts/refactor-verification/gui/desktop/run/gui.json`。覆盖 A/B/C 组勾选、网格键盘、同步确认、两次目录步骤与出片任务回看，切 C 后原批仍对应 A/B 两行。
- 受控单人控制器：新增 `leave_controller.test.js` 两例，覆盖旧意图作废后迟到 blocked 不续接、留下作废轮询后晚到 free 不关窗/不重挂计时器；`task_controller.test.js` 一例，覆盖旧批查询迟到不覆盖当前批。运行 `node --test ...leave_controller.test.js ...task_controller.test.js`，3/3。修复了测试暴露的真实缺陷：任务刷新未先核当前批、离页 `close()` 的旧变量名。
- 前端全量：`node --test` 27 个既有文件 + 2 个新文件，168/168 通过（`artifacts/refactor-verification/node-t02.log` 为新增前的 27 文件记录）。
- Release 身份：`artifacts/refactor-verification/bin/desktop/lumicraft-desktop-proto`，构建日志 `artifacts/refactor-verification/build-t02.log`；最终摘要见 T06。

## 边界

- 真 GUI 未重演可控竞态与发布故障；这些仍由既有 UI03/C11/FIX05 定向测试覆盖，不把本次 16/16 当成新功能的全量验收。
