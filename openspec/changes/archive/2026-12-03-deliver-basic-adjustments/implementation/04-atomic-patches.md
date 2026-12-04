# 04 · T04 原子补丁与默认值语义

日期：2026-12-03。状态：**T04 完成**。账本层补上「同值不推进代次」，并用整批失败、中间批失败、±0、归零、编辑顺序五组用例钉住原子性与默认值语义。

## 1. 改动

| 文件 | 内容 |
| --- | --- |
| `crates/lumicraft-service/src/gesture.rs` | `EditLedger::apply`：整批先构造候选并校验；与**当前草稿**同内容（含 ±0、空批、重复同值）不推进草稿代次或 `render_generation`；失败批完全不动草稿/代次 |
| 同上 | `has_draft()` 改为「草稿内容与确认内容不同」，`begin` 只注册令牌，首批非法不再表现为有草稿 |
| `crates/lumicraft-service/tests/edit_session.rs` | 新增服务层用例：失败批不改修订、代次、历史、保存状态与确认文档，下一批可继续并恰一修订 |

整批落地顺序未变：克隆草稿 → 逐补丁 `apply_patch`（作用域/规格/几何校验）→ `normalized` → `validate` → 一次性写回。任何一步失败都返回错误，候选不外泄。

## 2. 钉住的语义

- **首批非法不留草稿**：`begin` 后 `has_draft=false`；`[EV +0.5, brightness 2.0]` 失败后草稿仍等于确认文档，第一项合法值也不落地。
- **中间批失败保留上一候选**：先 `brightness .3`，再提交 `[contrast .2, brightness 2.0]` 失败；草稿仍是 `brightness .3`，曝光/裁剪/渐变与代次不变；随后 `contrast .2` 可从该候选继续。
- **±0／空批／重复同值不推进代次**：`0.0`、`-0.0`、空数组与重复 `0.4` 都不增加 `render_generation`；提交为 `Unchanged` 或恰一修订。
- **归零只删目标项**：在 EV .5 + brightness .3 + contrast .4 上把 brightness 置零，只剩两项，其它值不变，内容身份改变。
- **编辑顺序不改身份**：同组值两种写入顺序的 `content_key` 相同。
- **拖回确认值仍是真变化**：确认值为 +1 时把草稿拖回 0 会产生新修订（既有语义保留）；「无操作」只与**当前草稿**同值判定。

## 3. 测试与门禁

- 账本单测 16 条全过，其中新增：`failed_batch_is_atomic_and_first_batch_leaves_no_draft`、`middle_invalid_batch_keeps_previous_candidate_and_non_targets`、`zero_empty_and_repeat_batches_do_not_advance_generation`、`zeroing_one_key_removes_only_that_key_and_order_keeps_identity`。
- 服务层新增：`failed_batch_keeps_revision_history_generation_and_save_state`（真实 SQLite + 服务入口）。
- `./scripts/check.sh` 全绿（`artifacts/c05-verification/t04-gate.log`）。

## 4. 留给后续

- 终批非法必须取消而非确认上一候选：T18 在会话/所有权与前端接线里验；本任务只保证账本不自动确认。
- 「一个在途补丁、一个可替换待办」与最低可作废意图编号属 T18；本任务不引入调度节拍。
- 保存队列计数在本任务用服务状态与修订历史覆盖；真正的重复入队/事务计数在 T19/T30 取证。
