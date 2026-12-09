# C31 · 实施摘要 10 · 正式 Release GUI 主路径（2026-12-09）

## 结果

- 构建：`apps/desktop/scripts/build-candidate.sh` 产出当前提交 `.app`（DMG 环节被沙箱 hdiutil 拦截，与 C14 同；`.app` 已生成）。
- 构建身份：commit `0aff1fac`，二进制 sha256 `da648ae3…`，`.app` 位于 `artifacts/c31-verification/t14/LumiCraft.app`。
- 脚本：`artifacts/c31-verification/t14/c31_t14.py`（工具在 `~/Developer/tools/uiauto`，不入库）。
- 结果 `artifacts/c31-verification/t14/gui.json` = **10/10**：构建身份一致、隔离数据根启动、自动打开普通单人图、进程存活、主窗口有效、100% 平移拖拽手势、手势后存活与画布有效、截图 `gui-after-pan.png`。
- 私有样片只用 `datasets/person-samples/1CR59352.jpg`，只记匿名摘要，不入库。

## 边界

- T14 只跑一次真 GUI 主路径：启动 + 打开 + 平移手势 + 无崩溃 + 截图。缩放、LUT 强度拖动、确认蒙版修边的**像素对照**由自动化 T12 覆盖，不在 GUI 重复采。
- 未验证：GUI 中拖 LUT 强度、修边的真实手势（AX 工具可做但未在本轮执行）；阶段计数与有效帧的逐帧观测需 C32 接续。
- 不代签 C23/C32/C24。
