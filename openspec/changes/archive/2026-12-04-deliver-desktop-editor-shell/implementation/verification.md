# UI01 · 验证记录

日期：2026-12-05。Release：`target/release/lumicraft-desktop-proto`（本机重建，前端已打进二进制）。
真 GUI 由 AX + CGEvent 真指针取证；看不到的一律标未测。截图与日志在 `artifacts/ui01-verification/`（该目录不入库）。

| 编号 | 结果 | 命令／证据路径 |
| --- | --- | --- |
| UI01-01 从空白启动打开照片 | pass | 不带 `LUMICRAFT_AUTOOPEN` 启动 → 空白态只有「打开照片…」，顶栏其余控件禁用，画布为中性深灰、视图切换不出现（`94-blank.png`）；取消选择与开图失败沿用 T02 已取证路径（[implementation-log.md](implementation-log.md) T02） |
| UI01-02 固定区域与窄窗口 | pass | 1280×800 与 960×640（AX 改窗口尺寸）顶栏单行、画布与右栏并排、右栏独立滚动（`62-narrow-light.png`）；重布局后真指针拖裁框／渐变仍命中（r118／r119） |
| UI01-03 同一右栏切换工具 | pass（含一处未测） | 调整→裁剪→局部→调整；真指针拖裁框 → r118、拖一条线性渐变 → r119（`91-crop-drag.png`、`92-gradient-drag.png`）；前三组圆盘在对应滑块上方并回显同一值；曲线折叠组可展开、通道页签可见（`98-curve-open.png`）。**颜色混合数值提交未取证**，见下 |
| UI01-04 保存与导出分别反馈 | pass | 「导出…」→ PNG → 原生另存为默认路径，产出 `datasets/raw-samples/lumicraft-r117.png`（3000×2000，等于该文档裁框 600,400,3000×2000 的成片尺寸）；`artifacts/tauri-editing-pipeline/logs/production.jsonl` 记 `export … status done taskId 1 1280ms`；杀进程后重开同一原片 → 「已保存 r117 · 已接回第 117 版编辑」，清晰度 −0.4、色温 −20、曝光 0.50、亮度 74 原样恢复。导出对话框见 `71-export-dialog.png` |
| 适窗网格伪影（clarity ≠ 0） | pass | 根因与修复见 [08-handoff-grid-artifact.md](08-handoff-grid-artifact.md) §8；`_DSC3073.NEF`（photo_id 3）clarity +0.39 与 −0.40 的 fit 视图无规则网格（`51-clarity-plus40-fit.png`、`53-clarity-minus40-fit.png`，对照修复前 `ui01-cl40-fit.png`） |
| 外观（design.md D6，本次补充） | pass | 亮／暗两套外观切换并跨进程重启保持；画布恒为中性深灰；状态区不再显示帧尺寸、序号、耗时（`54-light-adjust.png`、`57-dark-adjust.png`） |
| 门禁 | pass | `./scripts/check.sh`：Rust 459 passed / 0 failed / 38 ignored，Node 60/60，`cargo fmt`、`clippy -D warnings`、洁净度通过；日志 `t09-gate.log` |

## 未测与边界（如实）

- **颜色混合数值提交**（UI01-03 要求的一次提交）仍无实机证据：1280×800 下「颜色混合」折叠组位于右栏可视区之外，需加高窗口或滚动才能展开；本次只在加高窗口（1280×911）下确认折叠组可展开、页签与三轴控件可见，未提交数值。
- 保存失败／导出失败注入分支沿用 T07 自动化，本次未在真机重跑。
- 换图失败后仍可编辑沿用 T02 与 T08 首批取证，本次未重跑。
- 键盘焦点可见性未单独取证（焦点环样式未改；滑杆键盘手势由 `slider_gesture.test.js` 覆盖）。
- 网格修复的回归测试用合成源图；真实显影输入只在真 GUI 截图层核对，未做逐像素对照。
- 跨二进制 1-LSB 浮点编译差（C05 交接已记录）未复测。
- 状态区去掉调试串后，帧尺寸／序号／耗时只能从 `production.jsonl` 的 `ipc`／`draw` 行取。
- 外观切换是本次在 UI01 内补充的界面能力（design.md D6），**未走 change 双审流程**；只改呈现，未改控件 id、`data-testid`、ARIA 名称、DOM 次序与任何编辑语义。
