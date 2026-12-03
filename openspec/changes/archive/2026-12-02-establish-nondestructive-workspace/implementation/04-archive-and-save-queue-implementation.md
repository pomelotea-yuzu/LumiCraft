# 04 · 存档、事务与保存队列实现（任务 1.3）

日期：2026-12-03。状态：**已实现，含跨进程强杀取证**。选型见 [02](02-archive-sqlite-selection.md)。

## 1. 落地位置

| 能力 | 文件 | 关键项 |
| --- | --- | --- |
| 存档与锁 | `crates/lumicraft-service/src/archive.rs` | `WorkspaceLock`（`flock` 非阻塞独占）、`Archive`、`SourceBinding`、`StoredRecord`、`Lookup`、`IncompatibleReason`、`TxBarrier` |
| 保存队列 | `crates/lumicraft-service/src/save.rs` | `SaveQueue`、`SaveTask`、`SaveState`、`AckOutcome`、`AbandonOutcome`、`SaveWorker`（后台写入线程） |
| 会话接线 | `crates/lumicraft-service/src/lib.rs` | `attach_archive(_with_barrier)`、`archive_note()`、`save_state()`、`has_unsaved_edits()`、`retry_save()`、`flush_saves()`、`request_leave()`、`cancel_leave()`、`give_up_and_leave()`、`abandon_saves()`、`close_archive()` |
| 崩溃窗口子进程 | `crates/lumicraft-service/src/bin/archive_child.rs` | `write`／`probe` 两种模式，只为把"已写未提交"变成可观察事实 |

## 2. 身份匹配与失败语义的实现要点

- **规范路径在前**：`open()` 先 `path.canonicalize()`（解析链接），再用该路径同次只读打开、
  计算 SHA-256 并把它冻结为会话重验路径。路径解析失败按打开失败报告，会话保持不变，
  绝不降级成"没有存档"。
- **查档四态可区分**：`Matched` / `SourceChanged` / `Clean` / `Incompatible`。
  先查路径＋摘要精确匹配；只有无精确命中且该路径存在其它摘要记录时才报"原片已变化"，
  此时既不加载也不覆盖旧记录。
- **条件更新**：`save()` 在 `BEGIN IMMEDIATE` 事务里先读旧修订，`stored >= new` 直接
  回滚并返回 `ArchiveError::Rejected`；`UPDATE ... WHERE photo_id = ? AND revision = ?`
  命中零行同样算失败——**条件更新零行不算保存成功**。
- **封档**：坏 JSON、未知 `document_schema`、成像版本不符的记录 → 实例内记住原因并
  拒绝后续一切写入（`Sealed`），记录原样保留，不用默认文档替换、不自动重存。
- **队列合并**：同一张图仅合并**尚未开始写**的旧待办；在途任务不撤销。
  同图只允许一个在途写。
- **回执归属**：`complete(id, revision, result)` 只在 `id` 与 `revision` 都与在途任务一致
  时才改状态；否则 `AckOutcome::Ignored`。因此"第 1 版的成功回执"不可能把第 2 版标成已保存。
- **状态四态**：`Unsaved / Saving / Saved / Failed`，只有与当前确认修订相符的成功提交才
  标 `Saved`；`Failed` 保留任务内容供 `retry_save()`，不依赖 UI 还留着那份编辑。
- **离页**：`request_leave()` 先取消草稿并冻结提交，再按"该修订是否已落库"给
  `Free / Waiting / Blocked`；`give_up_and_leave()` 只移除未开写待办，等待在途落定，
  **不回滚已提交事务**。
- **无档不写库**：修订 0 在类型上就被拒（`revision == 0` 直接 `Rejected`，
  且表上有 `CHECK (revision > 0)`）。

## 3. 测试证据

```
$ cargo test -p lumicraft-service --lib
archive::tests  8 passed
gesture::tests 12 passed
save::tests    11 passed
lib::tests      8 passed（C03 既有用例仍绿）
test result: ok. 61 passed; 0 failed; 0 ignored

$ cargo test -p lumicraft-service --test edit_session
test result: ok. 8 passed; 0 failed

$ cargo test -p lumicraft-service --test archive_crash      # 真实进程 + kill -9
test result: ok. 3 passed; 0 failed

$ cargo test -p lumicraft-service --test matrix_e2e
test result: ok. 11 passed; 0 failed; 1 ignored（依赖本机样片的既有忽略项，口径不变）

$ ./scripts/check.sh
hygiene: ok / fmt: ok / clippy -D warnings: ok / 全 workspace 测试: ok / node tests: ok
all gates: ok
```

### 3.1 跨进程强杀（W03 的核心判据）

`tests/archive_crash.rs` 用 `archive-child` 作为独立进程：子进程在事务里写完 B 之后落
`tx-written` 信号并停在未提交点，父进程**观察到信号**才 `kill -9`。

| 测试 | 做法 | 实测 |
| --- | --- | --- |
| `killed_inside_transaction_restores_the_previous_revision` | A（rev 1，ev=1.0）已落库；子进程写 B（rev 2，ev=4.0）后在事务内被强杀 | 重新开档：修订仍是 1，文档 `ev = 1.0`，记录条数 1 —— 恢复完整 A |
| `killed_after_commit_recovers_the_committed_revision` | 同上，但父进程先放行提交、看到 `tx-committed` 后再强杀 | 重新开档：修订 2，文档 `ev = 4.0` —— 恢复完整 B |
| `second_process_is_refused_without_touching_the_database` | 首进程持锁，第二进程尝试打开 | 子进程打印 `busy` 并以 0 退出；数据库文件**逐字节相同**；首进程释放后同一目录可重新打开并读回修订 3 |

锁是 OS 级的：强杀路径不执行任何清理代码，锁由内核随 fd 回收，因此"进程终止后可重新打开"
不依赖任何自绘的存活探测。

### 3.2 服务级端到端（`tests/edit_session.rs`）

| 测试 | 覆盖 |
| --- | --- |
| `open_edit_save_reopen_restores_the_saved_revision` | 打开不写库、两次提交合并成一次落库、重开命中修订 2、恢复后三类内容各自可继续编辑、重开无历史 |
| `continuous_drag_yields_one_revision_and_cancel_writes_nothing` | 连续拖动一个修订；取消的手势不落库；迟到确认被拒；存档里只有 1.4 那一版 |
| `undo_redo_are_new_revisions_and_persist` | 撤销作为新修订落库，重开读回撤销后的内容 |
| `replaced_source_is_reported_and_old_record_survives` | 同路径换内容报"原片已变化"、不加载旧编辑、两条记录并存；原字节放回原位重新精确命中 |
| `switching_photos_keeps_states_isolated` | A→B→A 的状态与记录完全隔离，各命中各自的 `photo_id` |
| `write_failure_leaves_page_dirty_and_retry_recovers` | 注入写失败 ⇒ `Failed` + `has_unsaved_edits` + 离页被 `Blocked`；取消离页恢复编辑；清除故障后重试落同一版 |
| `unattached_service_still_edits_and_exports_without_persisting` | 未接入存档：编辑可用、状态 `Detached`、不产生任何库文件 |
| `unreadable_path_is_an_open_failure_not_a_missing_archive` | 路径不存在报 `io.open.not_found`，会话与修订不变、不写记录 |

### 3.3 存档单元侧（`archive::tests`）

`open_creates_schema_v1_and_is_idempotent`、`identity_matching_distinguishes_clean_replaced_and_matched`、
`stale_and_zero_revisions_are_never_reported_as_saved`、
`corrupt_unknown_schema_and_versions_are_preserved_not_overwritten`、
`write_failure_is_reported_and_retry_after_clearing_succeeds`、
`second_holder_of_same_directory_is_refused_without_touching_db`、
`barrier_writes_inside_transaction_and_survives_killed_commit`、
`gradient_and_crop_survive_the_round_trip_bit_for_bit`
（用 `f32::from_bits(0xBE99999A)` 这种末位敏感值证明 typed JSON 不丢位）。

## 4. 尚未覆盖的部分（不得当作已验）

- W01/W05/W06/W07 依赖真 GUI 与裁剪/渐变的像素执行，属于第 2、3 节，本节点未触碰。
- 上面的证据是**进程内与跨进程的事务/状态证据**，不是"macOS 真 GUI 闭环"证据。
- 第二进程被拒绝后的 UI 提示文案与桌面接线属于 2.2／2.3。
