# 25 · T25 前后对比与真实离页（实施中：缺陷已修，真 GUI 过 9 项，局部与失败留页未过）

日期：2026-12-04。状态：**B04 服务侧＋前端＋真 GUI 主判据已闭环（§2、§3），但局部参与对比、保存失败留页与换图成功路径未过（§4）——T25 仍不勾。**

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

## 3. 真 GUI 取证（Release，普通图 `DSC_0055.JPG`，2026-12-04）

指针走 CGEvent、状态走 AX、请求形状与成因走落盘日志；构建提交 `7f2c722`＋`4c067c6`，
驱动 `artifacts/c05-verification/tools/t25-run.py`，逐行结果 `t25-gui.jsonl`（15 行）。

| 判据 | 实测 | 证据 |
| --- | --- | --- |
| B1 「前」锁住全部编辑入口（含撤销／重做） | 进入前可点 `['撤销']` → 进入后 `[]`，`全图／清除渐变` 同样为 false | `t25-gui.jsonl` B1、`t25-b0/b1-*.png` |
| B2 Fit 取景不变、只换观察配方 | `bytes fit+after 1928x1084@0,0 frame 723x1084` → `bytes fit+before 1928x1084@0,0 frame 723x1084` | `production.jsonl` ipc 行 |
| B3 对比来回不写修订 | 前后均「已保存 r168」 | `t25-gui.jsonl` B3 |
| B4 服务侧成因回显 | `diag` 行 `freeze{leave:false,compare:true,edit:true}` | `production.jsonl` diag 行 |
| B5 「前」下撤销／画布拖动／确认快照都不改文档 | 曝光保持 3.35、r168 不变、编辑键仍全灰 | `t25-gui.jsonl` B5、`t25-b2-attempts.png` |
| C1 100% 切「前」仍取同一块裁片（非零原点） | `full100+after …@0,3120` → `full100+before …@0,3120`（尺寸与原点逐字相同） | `t25-gui.jsonl` C1、`t25-c0/c1-*.png` |
| C2 100% 「前」同样锁住编辑入口 | 进入前可点 `['撤销']` → 进入后 `[]` | `t25-gui.jsonl` C2 |
| D1 取消选图（取消离页）不解开对比 | 面板确实打开并取消；`freeze{leave:false,compare:true,edit:true}`，编辑键仍全灰，r168 不变 | `t25-gui.jsonl` D1、`t25-d-cancel-leave.png` |
| E1 退出对比恢复编辑、回到「后」取景 | `撤销=true`，`full100+after …@0,3120` | `t25-gui.jsonl` E1、`t25-e-exited.png` |
| 前后画面确有不同而构图相同 | Fit 对：21.3% 像素变化、平均差 14.96；100% 对：54.0%、平均差 41.8；差异框落在画布＋被置灰的面板 | `t25-b0/b1`、`t25-c0/c1` 逐像素比对 |

## 4. 仍未满足的判据（T25 因此不勾）

1. **局部（渐变）参与对比**：`tasks.md` 要求「用同一确认裁剪和局部」比对，且 B04 要「局部 EV 不改全局 EV」。
   本轮真 GUI 里渐变始终建不起来——`工具=渐变` 已确认生效、同样的画布拖拽在 `裁剪` 下能出 r167，
   但渐变手势既不产生草稿也不报错（`gradientUsable` 与补丁形状都核对过）。
   先按 `untested` 登记，下一轮先定位是坐标、时序还是前端缺陷，再补判据。
2. **保存失败留页／重试**：需要注入写失败（C04 用只读目录），本轮未跑；「失败留页不误解冻对比」目前只有
   服务级用例 `cancelled_leave_does_not_thaw_the_compare_lock` 与 D1 的取消选图路径覆盖。
3. **退出进程丢草稿**与**切图丢草稿**：D1 只覆盖取消选择；换图成功路径未跑。
4. 裁剪确认态参与对比（`全图` 由 true→false 的那一组）本轮因最后一次拖拽未落修订而未取到，
   仅由 B1／C2 的撤销锁与 E1 的恢复证明同一机制。

