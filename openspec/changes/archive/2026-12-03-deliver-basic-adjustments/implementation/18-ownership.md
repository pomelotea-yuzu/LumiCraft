# 18 · T18 手势单一所有者及提交边界

日期：2026-12-03。状态：**T18 完成（编辑侧所有权与提交）**。会话代次、可作废意图号、补丁序号与统一门禁落在账本；生产页改走显式意图入口，最多一个在途补丁、一个可替换待办。

## 1. 实现

| 位置 | 内容 |
| --- | --- |
| `gesture.rs` | 新错误 `GestureOwned`（`service.gesture.owned`）。`begin_intent`：注册阶段不动草稿，已结算（含取消墓碑）或已有编辑权持有者时拒绝。`apply_intent(token,intent,seq,patches)`：序号严格递增、整批先校验；**首批非法作废意图不留草稿**，中间非法保持上一候选且不推进序号，两轴完整目标后到覆盖先到。`commit_intent`：首建草稿才产生修订；同值/回起点零修订；重复结束与取消后确认返回 `Unchanged` 受控回执。`cancel_intent`：可先于 `begin` 抵达（墓碑计数），重复取消幂等。 |
| 旧入口 | `apply_implicit`／`commit_current`／`begin_gesture`／`apply`／`commit`／`cancel` 在显式意图活跃或待登记时一律 `GestureOwned`；旧入口不能接管显式令牌，显式意图取消后恢复可用。 |
| `lib.rs` | 服务入口 `begin_gesture_intent`／`draft_apply_intent`／`draft_commit_intent`／`draft_cancel_intent`：与旧入口共用草稿镜像、渲染代次、确认发布与保存队列。 |
| `production.rs` | Tauri 命令 `prod_gesture_begin_intent`／`apply_intent`／`commit_intent`／`cancel_intent`；每次补丁批仍限 1–8 条。 |
| `production.js` | 手势先分配会话内递增意图再发请求；补丁带严格递增 `seq`；`applyPatches` 只保留一个在途请求与一个可替换待办（最新完整目标覆盖旧的）；松手先冲刷最新目标再确认一次；Escape 可取消尚未 begin 的意图；首批失败即丢弃该意图，中间失败保留候选。 |

## 2. 验证

`gesture.rs` 单元测试（23/23，含新增 7 条）：

- **最新完整目标恰一修订**：从 `(0,0)` → A `(+1 EV, +0.20)` → C `(+0.30, 0)`，候选为 C、确认前修订 0，确认后 `Committed{revision:1}`、撤销深度 1。
- **最终回起点零修订**：C 双轴回 0，`Unchanged{revision:0}`，无历史、无草稿。
- **首批非法**：不留草稿、不产生修订，迟到确认返回 `Unchanged`；该意图号被结算，迟到 `begin` 拒绝，新意图可重新开始。
- **中间非法**：上一候选保持，序号不推进，可重发同一序号；乱序序号拒绝。
- **最终非法**：取消后回到基线，不确认旧候选（修订 0）。
- **慢 begin**：第一批未到即确认 → `Unchanged`、零修订；旧入口 `apply_implicit/commit_current/begin_gesture` 全部 `GestureOwned`；取消显式意图后旧手势恢复。
- **取消先于 begin**：登记墓碑，迟到 `begin(7)` 拒绝；重复取消幂等。
- **重复结束**：第二次确认为 `Unchanged{revision:1}`，不复活草稿。
- 门禁：`./scripts/check.sh` 全绿（`artifacts/c05-verification/t18-gate.log`）。

## 3. 边界

- 预览取票节拍、视口发布与前后对比由 T19；生产画布的辅助功能单步与真实键盘连发由 T24 在 Release 构建复核。
- 本轮只改编辑所有权；Tauri 层 IPC 交错（旧会话／旧视图）由 T32。
