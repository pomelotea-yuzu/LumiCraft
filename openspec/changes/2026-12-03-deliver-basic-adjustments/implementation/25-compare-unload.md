# 25 · T25 前后对比与真实离页（实施中：服务／前端完成，真 GUI 待取证）

日期：2026-12-04。状态：**B04 服务侧与前端判据已闭环，真 GUI 逐项取证未跑**——因此 `tasks.md` 的 T25 仍不勾。

## 1. 按 B04／design §2 核对代码时发现的缺陷

逐条对照 `tasks.md` 的 T25 判据与验收矩阵 B04（「`前`禁所有编辑且不能被离页留页解冻」），以及 design §2「比较和离页是不同的禁编辑原因；解除任一原因不解除另一原因」，发现五处只有真核对才会暴露的问题：

| 缺陷 | 后果 | 修复 |
| --- | --- | --- |
| `EditLedger` 只有一个 `frozen: bool` | 停在「前」时被保存失败拦下 → 点「留下」调 `cancel_leave` → `unfreeze()` 一并解开对比冻结：画面还是原片，编辑却已解冻 | 冻结改为成因位图 `frozen_by: u8` + `FreezeReason{Leave,Compare}`；`freeze(reason)`／`unfreeze(reason)` 各解各的，`is_frozen()` 为任一成因 |
| `undo()`／`redo()` 不查冻结 | 「前」下撤销／重做照样产生新修订并排队保存，直接违反 B04 与 design §2「含画布、确认、撤销和重做」 | 两个入口先判 `frozen_by != 0` → `LedgerError::Frozen`，且**先判后弹栈**：被拒的撤销不消耗历史、不改重做栈、不推进修订 |
| 前端 `clear-crop`／`clear-gradient`／`undo`／`redo` 在「前」仍可点 | 按钮可点但服务必拒，界面是"一按就报错的假可用" | 新增 `applyEditLock(doc)` 统一一把锁：面板、局部曝光、两个清除键、撤销／重做同时按 `state.compare \|\| state.serviceFrozen` 置灰；`syncHistory` 只存深度，锁由这一条路径下发 |
| 预览请求把观察配方挤进取景模式（`mode:"before"` 固定 `Fit`） | 100% 切「前」退回适窗取景，与「后」不是同一坐标，B04 要求的"非零裁剪原点与平移的 100% 分别按同一已确认坐标比对"无从成立 | 请求拆成两轴：`mode` 只管取景（`fit\|full100\|cropview`），新增 `observe` 管配方（`after\|before`）。100% 切「前」继续取同一块裁片；未确认的整图工具视图按 `compareTarget` 退回成片 Fit |
| 进「前」不清 `state.draft` 与待办补丁 | 控件回填已被 Rust 取消的候选值，与画布上的权威确认文档脱节 | 进入前 `patchQueue.discard()`＋清草稿，并按 `prod_compare_enter`／`prod_compare_exit` 回传的**权威文档与 `freeze`** 回填（退出同样回传文档） |

- 权威性补齐：`prod_edit_status`、`prod_leave_poll`、`prod_leave_cancel`、`prod_diagnostics` 都回传 `freeze:{leave,compare,edit}`，并把同一份成因写进 `production.jsonl` 的 `diag` 行——真 GUI 与自动化才有可复核出处，不靠页面自己的布尔位猜。
- 改动文件：`crates/lumicraft-service/src/gesture.rs`、`src/lib.rs`、`apps/desktop/src-tauri/src/production.rs`、`apps/desktop/src/production.js`、`region.js`、`region.test.js`、`crates/lumicraft-service/tests/observation.rs`。

## 2. 本轮已落的证据

| 判据（B04 片段） | 实测 | 证据 |
| --- | --- | --- |
| 两种成因互不解除（账本级） | `leaving_page_cancel_does_not_thaw_the_compare_freeze`：叠加 Leave 后 `unfreeze(Leave)` 仍 `is_frozen`，`begin_gesture`/`undo` 均拒；`unfreeze(Compare)` 才恢复 | `cargo test -p lumicraft-service --lib`（78 passed） |
| 「前」禁撤销／重做且不动历史 | `compare_freeze_refuses_undo_and_redo_without_touching_history`：Frozen 后修订不变、`undo_depth` 不减、`redo_depth` 不变；退出后重做回到 `after_undo+1` | 同上 |
| 服务级「留页不解冻对比」 | `cancelled_leave_does_not_thaw_the_compare_lock`：`compare_frozen && !leave_frozen` → `request_leave` 叠加 → `cancel_leave` 后仍 `edit_frozen`，来回全程零修订零历史变化 | `cargo test -p lumicraft-service --test observation`（8 passed） |
| 同坐标比对 | `before_compares_at_the_same_confirmed_coordinates`：`Region{x:2,y:1}` 的「后」与「前」字节数同等于 `w·h·4`、像素不同；`Fit` 两种观察尺寸一致 | 同上 |
| 取景与观察两轴不串 | node `compare keeps the confirmed framing`：`crop` 工具下退回 `fit`，`view/gradient` 工具下保留 `full100` | `node --test apps/desktop/src/region.test.js` |
| 既有离页／对比语义未回退 | `edit_session`（14）、`observation` 原 6 条、`gesture` 原冻结用例全过 | 门禁日志 |

- 门禁：`./scripts/check.sh` 全绿（`all gates: ok`、`node tests: ok`），日志 `artifacts/c05-verification/t25-freeze-gate.log`。
- Release 重建（真 GUI 所用入口）：`artifacts/c05-verification/t25-release-build.log`（`tauri build --no-bundle` 成功）。

## 3. 剩余判据（下一轮真 GUI 逐项取证）

沿用 T23／T24 的 CGEvent＋AX 链（`artifacts/c05-verification/tools/`，禁用 Computer Use 坐标动作）：

1. 同一确认裁剪＋局部：Fit 切「前」首张有效帧、视口与文档逐项核对；再在含非零裁剪原点与平移的 100% 下切「前」，核对帧尺寸等于裁片且与「后」同坐标。
2. 「前」下画布拖动、面板、局部、清除裁剪／局部、撤销／重做全部不可改；`axdump` 读 `disabled`，`readstate` 读「已保存 rN」不变。
3. 保存失败／未落定 + 换图 → 离页对话框 → 点「留下」：`diag` 行应显示 `freeze{leave:false,compare:true,edit:true}`，控件仍锁；退出对比后恢复可编辑。
4. 对比来回全程修订与存档不变；只保存最后确认状态（切图／退出丢草稿、失败留页不误解冻）。
