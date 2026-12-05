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
