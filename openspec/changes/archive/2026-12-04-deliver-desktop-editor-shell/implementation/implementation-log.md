# UI01 · 实施记录

## 0 · 开工前置探通（2026-12-05）

- **环境可控确认。** Release 构建（含 T02 改动）+ `LUMICRAFT_AUTOOPEN` 启动，AXPress 切「渐变」工具后用 CGEvent 真指针拖动（`~/Developer/tools/uiauto/axlib.py`，进程 pid 直连），画布接到事件：渐变画出、松手结算、**已保存 r6**、预览 seq=4 呈现。C06 的「宿主抢前台导致指针事件到不了 Release 窗口」本轮未重现。
- **旧档接回确认。** `T12_landscape_retry.NEF`（photo_id 10）启动即接回 r5，AX 树可见「已接回第 5 版编辑」「已保存 r5」，窗口标题 LumiCraft、文件名徽标就位（T02 生效）。
- **发现的现状缺陷（进 T05）**：`production.js#endPointerDrag` 松手直接 `commitGesture()`，未先走 `patchQueue.finish()` 冲刷最新候选——与 review P1 指出一致，T05 改为松手先冲刷再至多确认一次。

## T01 · 布局与旧入口归属（2026-12-05）

- 映射表写入 design.md D5；C06 非默认记录复用 photo_id 10（r5，schema 2，90° 旋转 + 曲线端点 2900），导出对照 `artifacts/c06-verification/t12-photos/lumicraft-r5.png`。

## T02 · 默认启动与空白态（2026-12-05）

- `tauri.conf.json`：窗口 url 直接指向 `production.html`，标题 LumiCraft；应用标识 `app.lumicraft.prototype` 与存档目录不动。
- `production.html`：stage 内新增空白态（`#blank`，仅「打开照片…」）；文件名徽标 `#file-name`；原型链接、诊断按钮、diag 加 `data-dev` 默认隐藏。
- `production.js`：`setBlank()` 统一空白态开关（禁用全部照片态控件）；开图成功才更新文件名徽标与 `document.title`；失败/取消文案按有无会话区分；`prod_boot_hint` 新增 `dev` 标志（`LUMICRAFT_DEV=1`），dev 入口仅显式启用时显示。
- `production.rs`：`prod_boot_hint` 增加 `LUMICRAFT_DEV` 读取。
- 验证：Node 56 条全过；cargo check 过；AX 树确认空白态→开图→旧档接回路径（见开工前置）。

## T03–T07 · 工作区骨架与交互结算（2026-12-05）

- 骨架：单行顶栏（打开/文件名/工具页签/前后/撤销/重做/导出）、画布边缘适窗/100%、固定右栏（工具态同容器切换 + 「返回调整」）、低干扰状态区（保存徽标/查档/状态/错误/导出任务）。C09 照片条挂载点 `#strip-slot` 预留不渲染。
- 圆盘移入对应分组、置于滑块上方（panel.js 按圆盘 x 轴参数落组）；曲线/颜色混合 `<details>` 折叠默认收起。
- 移除主路径「确认快照」：画布/曲线松手走 `patch_queue.finish()` 冲刷后至多确认一次；曲线 `pointercancel` 独立取消；迟到回执守卫（手势取消后不回填草稿）。
- patch_queue 重写：预览等待期间的确认与新输入不再丢失；discard 作废本轮确认意图、新输入重新武装；commit 期间到达的 finish 由同次确认满足。
- 导出对话框（格式单选 + 草稿提示 + 会话在打开对话框时固定）+ 状态区导出任务取消。
- 真 GUI 冒烟（AX + CGEvent 真指针）：旧档接回、曝光滑杆拖动 r12、裁框真指针 r7、渐变真指针 r8/r11、撤销 r9/重做 r10 快照往返、窄窗 960×640 渐变 r11、导出对话框取消。

## T08 · 用户实测反馈与修复（2026-12-05，进行中）

用户人工验收发现两个现象，均定位并修复：

1. **进裁剪工具后点「适窗」画面停在棋盘格**。根因：裁剪工具契约是整图 G 视图（源图外棋盘格示意，C06 交接 §3）；此时 `state.view` 仍为 fit，`setView('fit')` 同值短路不刷新帧，画面留在工具视图。修复：①`setView` 同值点击也重新取帧；②裁剪工具下禁用适窗/100%（状态可辨，不再点了没反应）；③换图把工具态重置回「调整」，上一张图的裁剪视图不再残留到新图。
2. **换图后画面疑似没跳转**。档案层核实无误（prod_open 成功、`photo_id 10` 接回 r13、成片 4:3 为裁框正确比例、首帧已绘制）；观感来自①的工具视图残留，另有一次预览 promise 断链（`production.jsonl` 末帧完成后无新请求、无错误文案，`sample` 显示主线程空闲非 Rust 锁死）。修复：`requestPreview` 加 15s 超时自救（释放在途标记、显式报「预览请求超时」，允许下一次输入重新取帧）。

修复后 AX 复验：裁剪→调整→100%→适窗每步都有新帧（seq 2→5）；Node 60 条全过。

**待用户复验**：换图到另一张照片画面应立即切到新图调整态；裁剪视图棋盘格为契约示意，返回调整后恢复成片。

## T08 · 网格伪影定位与修复（2026-12-05，收口）

- **根因**（`crates/lumicraft-core/src/exec.rs`）：`scale_window_detail` 与 `fit_rotated` 把「源像素 → 输出单元」权重表建成**单值散射**（后写覆盖前写）。非整数缩放比下相邻两个输出区间共享边界源像素，单值表只记给后一个，输出单元权重和不再是 1，累加出的预乘 alpha 随 `frac(u0)` 起伏；`write_band_output` 又把它原样写成输出 alpha，`to_srgb8` 线性透传，前端把半透明帧盖在深色画布上 → 整幅乘性网格。clarity = 0 时 `neighborhood_ops()` 为 `None` 走正确的 `scale_window`，100% 走 `take_window_detail` 原样透传 alpha，所以只有「fit + 邻域算子」出问题。
- **修复**：新增 `ScatterMap`（两槽位；fit 只缩不放，源像素至多被两个相邻区间覆盖），两个调用点改为向**全部**目标散射，权重和恢复为 1。未改参数 `key`、未改 op 列表，预览与导出仍共用同一成像计划。
- **测试**：删掉两个 `#[ignore]` diag，新增 4 条（单位分解、r85 几何下 fit 带 detail 的不透明 alpha、identity detail 等于普通 fit、旋转 fit 带 detail 的不透明 alpha）。
- **真 GUI 复验**（本次会话）：`_DSC3073.NEF`（photo_id 3，r85 起，clarity 0.22 → 拖到 +0.39 与 −0.40）fit 视图截图无规则网格；证据 `artifacts/ui01-verification/51-clarity-plus40-fit.png`、`53-clarity-minus40-fit.png`，对照修复前 `ui01-cl40-fit.png`。
- **说明**：交接文档原写「r85 = photo_id 10」有误，实际是 photo_id 3（framing 中性，走 `scale_window_detail` 而非 `fit_rotated`）；「周期 7」是分析脚本每 2 px 采样的混叠谐波，真基频周期 2.3293 px。详见 [08-handoff-grid-artifact.md](08-handoff-grid-artifact.md) §8。

## T08 · 导出真 PNG、关进程重开与指针复验（2026-12-05，收口）

- **导出**：修复后的构建上按「导出…」→ PNG → 原生另存为默认路径，产出 `datasets/raw-samples/lumicraft-r117.png`（3000×2000，等于该文档裁框 600,400,3000×2000 的成片尺寸）；`production.jsonl` 记 `export … status done taskId 1 1280ms`。
- **关进程重开**：杀进程后用 `LUMICRAFT_AUTOOPEN` 重开同一原片，状态区「已保存 r117 · 已接回第 117 版编辑」，清晰度读数 −0.4、色温 −20、曝光 0.50、亮度 74 原样恢复。
- **真指针复验**：裁剪工具拖框 → r118；局部工具拖一条线性渐变 → r119；返回调整后画布与右栏正常。窄窗 960×640（AX 改窗口尺寸）顶栏不折行、画布与右栏仍并排。
- **门禁**：`./scripts/check.sh` 全绿（Rust 459 passed / 0 failed / 38 ignored，Node 60/60，fmt、clippy、洁净度通过），日志 `artifacts/ui01-verification/t09-gate.log`。

## 界面视觉刷新（2026-12-05，design.md D6）

- `production.html` 视觉层重做：零饱和中性灰、亮／暗两套 CSS 变量、画布恒为中性深灰；顶栏三段式（文件／分段工具页签／操作），「亮色／暗色」按钮切换外观并记 `localStorage`；右栏扁平分节、细轨滑杆（双向参数从中点起填）、中性二维圆盘（四边方向标 + 右侧两轴读数）、非零参数读数加粗且复位按钮按需显隐；状态区去掉帧尺寸／序号／耗时调试串。
- `production.js`：新增 `applyTheme`／主题切换、`syncSliderVisuals`（填充与「已修改」标记，按控件当前值派生）、`syncCompareButton`（前／后开关态回显）；去掉预览成功后的调试 `status(...)`。
- `panel.js`：圆盘 DOM 改为「四边方向标 + 右侧读数行」，fieldset／legend／圆盘／滑块次序与全部 `data-testid`、ARIA 名称不变；`panel.test.js` 等 60 条 Node 测试未改即通过。
- 未改：手势绑定、补丁与确认路径、坐标与帧门禁、任何成像选项。

