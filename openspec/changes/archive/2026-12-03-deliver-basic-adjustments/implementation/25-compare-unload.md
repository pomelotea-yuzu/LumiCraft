# 25 · T25 前后对比与真实离页（完成）

日期：2026-12-04。状态：**完成——五处缺陷修复＋服务侧／前端用例＋真 GUI 二十二项判据逐项过，含写失败留页、成功换图与退出进程丢草稿、整图工具草稿取消回确认视口。**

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

指针走 CGEvent、状态与控件可用位走 AX、请求形状与成因走落盘日志；驱动
`artifacts/c05-verification/tools/t25-run.py`，逐行结果 `t25-gui.jsonl`。
最终一轮的确认状态是：**裁剪＋渐变＋局部 EV −5.0＋曝光 1.35／色温 0.39，r173**——
即 B04 要求的「同一确认裁剪和局部」。

| 判据 | 实测 | 证据 |
| --- | --- | --- |
| B1 「前」锁住全部编辑入口（含撤销／重做／清除裁剪／清除渐变） | 进入前可点 `['撤销','全图','清除渐变']` → 进入后 `[]` | `t25-gui.jsonl` B1、`t25-b0/b1-fit-*.png` |
| B2 Fit 取景不变、只换观察配方 | `fit+after 1928x1084@0,0 frame 1928x659` → `fit+before 1928x1084@0,0 frame 1928x659` | `production.jsonl` ipc 行 |
| B3 对比来回不写修订 | 前后均「已保存 r173」 | `t25-gui.jsonl` B3 |
| B4 服务侧成因回显 | `freeze{leave:false,compare:true,edit:true}` | `production.jsonl` diag 行 |
| B5 「前」下撤销／画布内拖动／确认快照都不改文档 | 曝光保持 1.35、r173 不变、编辑键仍全灰 | `t25-gui.jsonl` B5、`t25-b2-attempts.png` |
| C1 100% 切「前」仍取同一块裁片（含非零裁剪） | `full100+after 1928x858@0,0 frame 1928x858` 与 `full100+before` 逐字相同；成片网格 858≠整图 1084 证明裁剪生效 | `t25-gui.jsonl` C1、`t25-c0/c1-100-*.png` |
| C1b 非零平移下的同坐标比对 | 另一轮（无裁剪、pan=3120）：`full100+after …@0,3120` → `full100+before …@0,3120` | `t25-gui.jsonl` 11:15 的 C1 行 |
| C2 100% 「前」同样锁住编辑入口 | 进入前可点三项 → 进入后 `[]` | `t25-gui.jsonl` C2 |
| D1 取消选图（取消离页）不解开对比冻结 | 面板确实打开并取消；`freeze{leave:false,compare:true,edit:true}`，编辑键仍全灰，r173 不变 | `t25-gui.jsonl` D1、`t25-d-cancel-leave.png` |
| E1 退出对比恢复编辑、回到「后」取景 | `撤销／全图／清除渐变` 恢复 true，`full100+after …` | `t25-gui.jsonl` E1、`t25-e-exited.png` |
| F1 局部 EV 不改任何全局项 | 局部 −2.05 → −5.00，十四项逐项差值 < 1e−6，仅 +1 修订（r173） | `t25-gui.jsonl` F1 |
| 前后画面确有不同而构图相同 | 带裁剪＋局部的 Fit 对：画面区 19.2% 像素变化、平均差 9.2（全图 29.6%／11.39 含被置灰的面板） | `t25-b0/b1` 逐像素比对 |

### 保存失败被拦下这一支（`LUMICRAFT_VERIFY_FAULT=archive-write`，r175）

| 判据 | 实测 | 证据 |
| --- | --- | --- |
| G1 写失败显式落到角标 | 「保存失败 r175 · service.archive.write_failed」 | `t25-gui.jsonl` G1 |
| G2 失败拦住换图并给出留下／重试／放弃 | 对话框三键齐全，角标仍是同一版失败 | `t25-gui.jsonl` G2 |
| G3 失败留页不解冻对比 | `freeze{leave:false,compare:true,edit:true}`，进入「前」前可点的编辑键仍全灰，修订不变 | `t25-gui.jsonl` G3 |
| G4 失败可重试且不偷改确认状态 | 重试后角标仍是 r175 失败，编辑仍被对比锁住 | `t25-gui.jsonl` G4 |
| G5 退出对比恢复编辑（失败不吞掉解冻） | `撤销／全图／清除渐变` 恢复可点，角标不变 | `t25-gui.jsonl` G5、`t25-g-failed-save*.png` |

存档实路径（本机，供后续任务复用）：`~/Library/Application Support/app.lumicraft.prototype/workspace/lumicraft.edits.sqlite3`。

### 取证过程里纠正的两条误判

- **渐变拖不出草稿不是产品缺陷**：`main` 的画布带被页脚挤压后，我的拖拽起点始终落在画面外，
  `gradientUsable` 正常拒绝。按几何行算出画面矩形再拖，第一次就产生 r172。
  但页脚布局确有真问题：`main { height: calc(100vh - 172px) }` 猜页脚高度，诊断块一展开整页就溢出，
  画布被推出可视区——已改为整页列弹性布局（`production.html`）。
- **100% 平移方向**：负 delta 才是往画面深处平移，正 delta 被夹回 0；驱动已按此固定。
- NSOpenPanel 的文件行是虚拟化的（AX frame 落在窗口外），点不到也按不动；在列表里**直接敲文件名**
  走 type-select 才能选中，再 `AXPress Open` 才真的换图。Escape 同理要先 `focuspress` 给 DOM 焦点。
- 顺手补了一条真实可用性缺口：渐变端点被丢弃时原先完全静默，现在区分
  「映射未就绪」（报错）与「端点超出画面」（状态行提示）。

## 4. 真 GUI 补完：换图、工具草稿、退出进程（第二轮）

驱动 `t25-run.py` 的 H／I／J 三段，与前面各段同一 Release 构建：

| 判据 | 实测 | 证据 |
| --- | --- | --- |
| H1 换图前确有活跃草稿 | 曝光 0.00 → 按住拖到 −5.00，修订仍 r0 | `t25-gui.jsonl` H1 |
| H2 成功换图丢草稿、会话重建 | 面板敲文件名走 type-select → `Open` 真换图；源 `ordinary 5568×3712` → `ordinary 3712×5568`，修订换成该图自己的 r173，`看「前」` 复位，−5.00 草稿不残留 | `t25-gui.jsonl` H2、`t25-h-switched.png` |
| I1 整图工具草稿 Escape 取消后回确认视口 | 100% 平移 → 进裁剪拖出草稿 → `focuspress 看「前」 53` 取消 → 切回查看的取景串与进工具前逐字相同（`full100+after 1928x858@0,0`），修订不变 | `t25-gui.jsonl` I1 |
| I2 「前」不用整图工具帧 | 停在裁剪工具切「前」出帧 `full100+before 1928x858@0,0`，与确认后同坐标 | `t25-gui.jsonl` I2、`t25-i-before-from-tool.png` |
| J1 带草稿强杀进程 | 确认 0.00、草稿 3.55、r0 未推进时 `pkill` | `t25-gui.jsonl` J1 |
| J2 重开后只剩最后确认状态 | 十四项全部回到确认值（`dirty` 为空）、角标「已保存 r0」 | `t25-gui.jsonl` J2、`t25-j-relaunched.png` |
| E1（重判）退出对比恢复 | `freeze{leave:false,compare:false,edit:false}`、面板控件重新可用、`full100+after` | `t25-gui.jsonl` E1 |

- 判据修正：E1 原先要求「撤销恢复可点」，但新会话（r0）本就没有历史；正确判据是对比锁解除 + 面板可用 + 取景回到 `after`，已按此重跑通过。
- 方法学（写进 HANDOFF 防重复踩坑）：面板文件行虚拟化、`<select>` 必须走菜单、Escape 需先 `focuspress` 给 DOM 焦点、拖拽必须落在按 `geometry` 行算出的画面矩形内。

## 5. 结论

T25／B04 的全部判据——Fit 与 100% 按同一已确认坐标比对、「前」禁所有编辑入口（画布、面板、局部、清除键、撤销／重做）、取消离页与失败留页都不误解冻对比、退出对比恢复、只保存最后确认状态、切图与退出进程丢草稿、整图工具草稿取消回确认视口、局部 EV 不改全局 EV——均有服务级用例 + node 回归 + 真 GUI 逐行证据。**T25 勾选完成。**
