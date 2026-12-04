# C06 · 验证记录

日期：2026-12-04。Release：`target/release/lumicraft-desktop-proto`（本机重建于 T12 收尾）。
真 GUI 步骤由交付方人工操作、小沃按 AX 驱动与窗口截图取证；看不到的一律标未测。

| 编号 | 结果 | 命令／证据路径 |
| --- | --- | --- |
| C06-01 构图工具与旋转 | pass（按钮路径） | Release 生产页打开真 RAW `T12_landscape_retry.NEF`，工具切“裁剪”、点“↻ 右转”→ 角标 r1、画布由 5568×3712 横置为 785×1178 cropview；`artifacts/c06-verification/gui/t12-reset-ready.png`。纯几何与整数转框回归见 [11-automated-evidence.md](11-automated-evidence.md) |
| C06-02 曲线编辑 | pass | 用户把总通道端点输出改为 2900 → 落库 r2（`curves.rgb.points[1].y=2900`）；重启后输入框仍显示 2900；`t12-committed-r3.png`、`t12-restart-restored.png`；单测 `curve_editor.test.js` |
| C06-03 颜色混合 | pass | 用户提交蓝域饱和度后落库 r3=49；T12 反馈后合并读数与精调为**同一个输入框**，重建 Release 并重启仍显示 49；`t12-restart-restored.png`；`color_mix_panel.test.js`（6 条，含“无独立 output”断言） |
| C06-04 预览与成片同快照 | pass | T11 的 15 条受影响 ignored 专项实跑 + `composition_pixels` 6 条 + 真 RAW C06-04 对照（详见 [11-automated-evidence.md](11-automated-evidence.md)）；GUI 导出 `t12-export-r5.png`：3712×5568、RGBA、alpha 全 255（20,668,416 像素无一透明） |
| C06-05 对比／撤销／重做／重启续编 | pass | 看「前」后控件 `en=0`、截图与「后」不同（`t12-compare-before.png`）；撤销落库 r4 蓝饱和度 0、重做 r5 恢复 49（截图 `t12-undo.png`／`t12-redo.png`）；真进程重启后状态栏“已接回第 5 版编辑”，曲线 2900、蓝域 49 原样恢复（`t12-restart-restored.png`） |
| 预览细格子（用户提问） | 已解释，不影响成片 | 裁剪工具“看完整 G”时 WebKit 用棋盘格示意源图外透明区；同快照导出 PNG 的 alpha 全 255、无格子。若后续要改成纯色遮罩属观感变更，非本次判据 |
| 门禁 | pass | `./scripts/check.sh`：453 passed / 0 failed / 38 ignored，Node 56/56；日志 `artifacts/c06-verification/t12-gate.log`（含单框改动后的重跑） |

## 未测与边界（如实）

- B11／B12／L02 仍 `untested`（C05 交接明确未签收）；io 层 21 条 ignored 因 C06 未改 io crate 未重跑，沿用 C05 证据。
- 真 GUI 只覆盖了按钮点击与数字输入；**裁框拖拽、拉水平两点手势、曲线图上直接拖点、混色滑杆拖动**没有系统级指针取证（前台焦点被宿主应用抢回，事件到不了 Release 窗口），不冒充通过。
- 预览棋盘格的观感未改；导出已核实不受影响。
- 手动操作期间出现过一次草稿未确认（滑杆 53、精调框 49、角标停 r2）；点“确认快照”后落库 r3 且两个读数统一。该过程已作为草稿/确认语义的证据，不是回读 bug。
