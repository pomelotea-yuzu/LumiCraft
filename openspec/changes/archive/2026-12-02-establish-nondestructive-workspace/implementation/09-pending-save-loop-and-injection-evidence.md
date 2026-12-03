# 09 · 待保存／失败提示闭环与注入证据（任务 2.3 之三／三）

日期：2026-12-03。范围：设计 §2「显示『未保存／保存中／已保存／保存失败』…失败可重试，
退出或换图遇失败应留在当前页或由用户明确放弃」，以及 2.3 要求的
「对注入的旧帧、预算拒绝及输出失败提供可复核证据」。

## 1. 放弃之后仍能重试

`retry_save()` 原先只重放"失败记录"（`queue.retry()` 取 `failed_task`）。但**明确放弃**会把
待办和失败记录一起清空（`abandon()` 的既定语义，不回滚已提交事务），于是 07 号文档记下：
「放弃后若用户选择留下并想重试 ⇒ 重试按钮永远无处可试」。这等于把"失败可重试"在最需要它的
那条路径上砍掉了。

现在 `retry_save()`（`crates/lumicraft-service/src/lib.rs:1111`）在没有失败记录时改为：
读当前确认修订 → 若它尚未落库 ⇒ 按现值重新入队一次 → 确实排上了才回 `Ok`；
已保存／无会话／未接入存档仍回 `service.stale.nothing_to_retry`（不是静默成功）。

前端不需要新接口：`prod_save_retry` 仍然是"重试 + 等落定 + 回四态"，
落定成 `saved` 就按原离页意图继续（退出→关窗，换图→提示可重选）。

## 2. 三类注入的可复核证据

新增 `crates/lumicraft-service/tests/exit_export_injection.rs`（4 条），走的是界面上真实存在的
入口——`request_preview` 调度、`execute_preview`、`complete_preview`、`submit_export`/`run_export`：

| 注入 | 用例 | 必须成立 |
| --- | --- | --- |
| 旧会话的在途帧（换图插在渲染中间） | `frames_from_a_replaced_session_cannot_paint_the_new_photo` | `execute_preview` 回 `service.stale.preview_context`；回执不得产生 `FrameAccepted`；新会话照常出帧——拒绝不是粘性的 |
| 已取消草稿的帧与其迟到错误（Esc／pointercancel 插在渲染中间） | `a_cancelled_draft_invalidates_its_frame_and_its_late_error` | 帧算得出来但作废原因对得上渲染代次（`RejectReason::StaleEdit`）；同一票二次回执不得再抛 `Failed`（迟到错误不能替已作废的票污染错误条）；文档与修订不留痕迹 |
| 预算拒绝 | `budget_rejection_explains_itself_without_touching_the_edit` | 预览帧预算压到 1 字节 ⇒ `service.budget.preview_frame` 稳定码（界面能区分「画不出来」和「图坏了」），`rejects` 计数上涨，而文档、修订、撤销深度、保存角标一字不动；编码预算同理 ⇒ 不落成片名、槽位归还 |
| 输出失败 | `export_failure_is_attributed_to_the_task_not_to_the_photo` | 注入 `Faults::BeforeWrite`（裁剪＋渐变已落库的第 2 版）⇒ 失败带 `io.*` 稳定码、不占目标名、不留 `.lumicraft-*` 临时文件；照片的修订／文档／撤销／角标全部不变；`export_busy()` 释放；关档后库里仍是完整的第 2 版——导出失败不波及存档 |

## 3. 证据

```
$ ./scripts/check.sh
hygiene: ok / cargo fmt --check: ok / clippy --workspace --all-targets -D warnings: ok
cargo test --workspace: ok / node tests: ok（region.test.js 14 passed / 0 failed）
all gates: ok

lumicraft-core 83 | lumicraft-io 97(3 ignored) | lumicraft-service 61
edit_session 11(+1) | exit_export_injection 4(新) | matrix_e2e 13(1 ignored) | observation 6
composition_pixels 5 | archive_crash 3 | desktop-proto 9 | pipeline_e2e 3(1 ignored)
```

`edit_session` 10→11（放弃后重试），新增 `exit_export_injection` 4 条。
逐条断言见上表；跑法：

```
cargo test -p lumicraft-service --test exit_export_injection --test edit_session
```

## 4. 与验收矩阵的对应

- **W03**（持久化故障与过期写）：注入写失败、过期保存、迟到回执的状态机断言在
  04 号文档的队列用例与本文档的 `retry_after_give_up_requeues_the_unsaved_revision`
  （`edit_session`，10→11）；换图与退出的确认贯通在 07。
- **W06**（共享像素与快照）：导出不含活跃草稿、迟到对话框不替另一张图接纳、别名目标早拒，
  见 08 号文档；本文档补上"失败归属任务、不写当前照片状态"。
- **W07**（调度与轻量回归）：旧帧与预算拒绝的服务侧证据在本文档；
  Release 真 GUI 的时序样本（冷开首帧、空闲 RSS、暖切图、拖动重叠）仍属 3.1／3.2。

## 5. 本节点**没有**验的（不得当作通过）

- 这些结论目前都是**服务层 + 纯函数层**的证据。真 GUI 里错误条上是否真的显示出该稳定码、
  点红钮是否真的被拦下、原生另存为面板返回的路径形状（字符串还是 `{path}`），
  都要靠 3.1／3.2 的 Release 构建 + AX 自动化复跑确认。
- 预算租约与 RSS 的同口径样本对照 C03 数据，属 3.2，不在本节点声称范围内。
- **Cmd+Q 退出应用**这条路径没有单独取证：拦截挂在窗口的 `CloseRequested` 上，macOS 下 Quit
  是否逐窗经过该事件、以及 `RunEvent::ExitRequested` 是否需要一并接住，都要在 3.1 的真 GUI
  复跑里确认。不假设已覆盖；强杀路径由 OS 释放 flock，是设计 §2 已声明的边界。
