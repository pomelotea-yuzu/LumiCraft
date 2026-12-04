# 24 · T24 逐类验证输入与撤销（完成）

日期：2026-12-03。状态：**完成——真 GUI 全判据取证，并修复 T23/T24 实测暴露的滑块收尾与圆盘失焦缺陷。**

## 1. 实测暴露的缺陷与修复（挂账本 change，未开新 change）

| 缺陷 | 证据 | 修复 |
| --- | --- | --- |
| `bindSlider` 用 `change` 收尾：键盘连发被切成多段 | 修复前 6 次方向键 → r134→r136 **两修订** | 新增 `slider_gesture.js` 纯状态机：指针 `pointerup`、键盘 `keyup`、辅助功能 `change` 各自收尾；合成 `change` 不二次确认 |
| 窗口失焦不取消草稿（违反 design §2「失焦取消优先」） | `draghold` 色温 0.64 → 切 Finder → 回前台仍 0.64、修订不变 | `bindSlider` 加 `window blur → cancel`；`bindDisc` 补 `lostpointercapture` 与 `window blur → abort` |
| 同窗口控件失焦误提交指针手势 | 代码审阅（原 `blur → finish` 无来源区分） | 状态机区分：同窗口 `blur` 只收尾键盘手势，指针不收尾 |

- 改动文件：`apps/desktop/src/production.js`、`slider_gesture.js`（新）、`slider_gesture.test.js`（新，5 条）、`scripts/check.sh`（纳入门禁）。
- 门禁：Node 36/36、cargo 全过，`artifacts/c05-verification/t24-fix2-gate.log`；Release 重建 `t24-rebuild2.log`，最终构建即本轮全部复验所用。

## 2. 判据与证据（真 GUI，普通图 `DSC_0055.JPG`）

| 判据 | 实测 | 证据 |
| --- | --- | --- |
| 拖动中草稿可见、修订/保存数不变 | 32 步拖动 8 次采样：色温 0.01→0.66 递增，修订全程 r100（随后 r101 恰 +1） | `t24-input-undo.jsonl` S1 |
| 每盘长拖恰一修订 | 三盘各 +1 修订、两轴按方向变化（r120→121/122→123/124→125） | `t24-input-undo.jsonl` S2b |
| 非配对滑块独立 | 色调单滑块 +1 修订 | `t24-input-undo.jsonl` S2 |
| 撤销/重做恢复两轴、深度同 T18 | 提交两轴 → 撤销回 before 且 redo 可用 → 重做恢复最终值 | `t24-input-undo.jsonl` S3 |
| 撤销后新编辑清空 redo | redo true→false（r130→131） | `t24-input-undo.jsonl` S3b |
| Escape 取消不误提交 | 草稿 0.66 → Escape → 回 0、修订不变（r132） | `t24-input-undo.jsonl` S4b |
| 丢 `pointerup` 的草稿 + 快照补落定 | 快拖值变修订未变 → 确认快照 +1（r132→133） | `t24-input-undo.jsonl` S5b |
| 键盘连发至抬键是一段 | **修复后** 6 次方向键 → r143→144 恰 1 修订、曝光 +0.20 | `t24-final.jsonl` FIX-键盘连发×6 |
| 辅助功能单步独立 | `axstep` ×3 → 曝光 +0.10、r147→149，每步 change 独立收尾 | `t24-final.jsonl` FIX-AX单步×3 |
| 窗口失焦取消优先 | **修复后** `draghold` 0.64 → 切 Finder → 回前台归 0、r153 不变（复核两次） | `t24-final.jsonl` FIX-失焦取消×2 |

## 3. 过程说明

- 早期两轮取证（`t24-input-undo.jsonl` 29 行、`t24-final.jsonl` 前段）含滚动未复位/坐标落空导致的空 delta 行，原样保留；判据以 S1/S2b/S3/S3b/S4b/S5b 与 FIX-* 行为准。
- 期间应用重启后曾出现整窗灰屏：原因是文件对话框以 sheet 形式未干净关闭 + 应用失焦；按 handoff 记录的 `G.open_photo`（AX 逐层导航 + `AXOpen` 文件行）重开图后恢复正常。不是成像缺陷。
- 本任务为缺陷修复 + 真机验收；未改成像算法、未扩大支持清单、不 push、不打 tag。T25 起继续。
