# UI01 交接（归档，2026-12-05）

`2026-12-04-deliver-desktop-editor-shell` 已归档。后续 C07／C09／UI02 从本页与
`implementation/verification.md` 接手；判据与未测状态不因归档改判。

## 1. 交付了什么

- 正式启动直接进工作区：空白态只有「打开照片…」，诊断与原型入口只在 `LUMICRAFT_DEV=1` 时出现。
- 固定区域：单行顶栏（打开／文件名／分段工具页签／前后对比／撤销重做／外观／导出）、大画布、固定右栏、低干扰状态区；
  视图切换在画布边缘，裁剪工具下禁用。
- 同一右栏容器切换「调整／裁剪／局部」，前三组圆盘在对应滑块上方，曲线与颜色混合默认收起。
- 保存与导出分别反馈；导出走对话框 + 既有后台任务，状态区可取消。
- 界面呈现（`design.md` D6）：零饱和中性灰、亮／暗两套外观（顶栏按钮切换，记 `localStorage`，默认亮色）、
  画布恒为中性深灰、细轨滑杆与非零参数读数加粗、状态区不再显示帧尺寸／序号／耗时。
- 顺带修掉一个 C05 能力域的渲染缺陷：适窗 + 邻域算子（clarity ≠ 0）的整幅规则网格，根因与修复见
  `implementation/08-handoff-grid-artifact.md` §8。

## 2. 证据状态（如实）

- **pass**：UI01-01～04 的真 GUI 主路径（空白态、窄窗 960×640、工具切换与真指针裁框／渐变、
  PNG 导出、关进程重开接续）；网格修复在 clarity +0.39／−0.40 的真 GUI 截图层核对；门禁全绿
  （Rust 459 passed／0 failed／38 ignored，Node 60/60）。逐项见 `implementation/verification.md`。
- **untested**：颜色混合数值提交（1280×800 下该折叠组在右栏可视区之外）；保存失败／导出失败注入分支
  本次未在真机重跑（沿用 T07 自动化）；网格修复的回归测试用合成源图；跨二进制 1-LSB 浮点差未复测。
- **未走双审**：D6 的外观切换是实施中补充的界面能力，只改呈现（id、`data-testid`、ARIA、DOM 次序与编辑语义全部保留），
  没有另开 change，也没有经过非作者审阅。

## 3. 接手必读的事实

- 自动化仍靠 AX + CGEvent：`app_pids()` 会返回多个 pid，用 `windows(pid)` 过滤；`osascript` 无自动化授权（-1743），
  提前台用 `AXFrontmost`（`set_attr(app_element(pid), "AXFrontmost", kCFBooleanTrue)`）或点标题栏；
  `AXValueCreate` 必须先设 `restype/argtypes`，否则改窗口尺寸会静默失败。
- 原生文件面板（NSOpenPanel／NSSavePanel）收不到 CGEvent 键盘：开图用 `LUMICRAFT_AUTOOPEN`，
  导出用另存为面板的默认路径 + AX 按「保存」。
- 右栏在 1280×800 下需要滚动才能看到曲线／颜色混合；折叠组用真实指针点击可展开（AXPress 对 `<details>` 无效）。
- 帧尺寸、序号、耗时与快照 ID 不再进状态区，只在 `artifacts/tauri-editing-pipeline/logs/production.jsonl`
  的 `ipc`／`draw` 行；取证改看日志。
- 网格修复的判据口径：适窗重采样在带邻域算子时必须保持单位分解与不透明 alpha；fit 只缩不放，
  一个源像素至多被两个相邻输出区间覆盖（`ScatterMap` 两槽位）。

## 4. 给后续 Change 的接入入口

- **C07 局部调整**：右栏工具态已有「局部 · 线性渐变」容器（`#local-controls`、`#local`、`#local-out`、
  `#clear-gradient`），新增局部工具沿用同一容器切换与 `setTool()`；`#strip-slot` 仍是照片条挂载点（不渲染）。
- **C09／UI02**：风格浏览与组图不要新起编辑器；右栏固定容器与顶栏三段式已定，新增入口按 D2／D6 的视觉规则接。
- **构建与启动**：`cd apps/desktop && npm run build:release`（前端打进二进制，改前端必须重建）；
  `LUMICRAFT_AUTOOPEN=<原片绝对路径> ./target/release/lumicraft-desktop-proto`；门禁 `./scripts/check.sh`。
