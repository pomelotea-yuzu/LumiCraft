# 07 · 窗口退出与换图的权威拦截（任务 2.3 之一／三）

日期：2026-12-03。范围：设计 §1「换图／退出进入离页状态…旧回执不能解锁离页…取消离页恢复编辑，
放弃先移除未开写待办，等待在途事务落定后离开」，以及验收矩阵 W03 的「验证换图与退出确认」。

## 1. 关闭判定挪到 Rust

06 号文档明确留了口子：`beforeunload` 只是"问一次"，拦不住 Tauri 销毁窗口。本节把权威判定
真正落到壳层：

- `apps/desktop/src-tauri/src/lib.rs:573` 注册 `.on_window_event(production::on_window_event)`。
- `production.rs:740` `on_window_event`：
  - `CloseRequested` → `service.request_leave()` → 判定表 `close_action()`（`production.rs:730`）：
    `Free`／`NoSession` 放行，`Waiting`／`Blocked` 调 `api.prevent_close()` 把窗口留在当前页。
  - 放行分支先 `service.close_archive()`（停写线程 + checkpoint + 释放工作区 flock），再让窗口走，
    锁不跟着窗口一起悬着。
  - `Destroyed` 也调一次 `close_archive()`：覆盖没经过 `CloseRequested` 的销毁路径；该调用幂等。
  - 每次判定写一行 `artifacts/tauri-editing-pipeline/logs/production.jsonl`：
    `{"event":"close-request","status":…,"revision":…,"code":…}`，真 GUI 复核时可对着日志确认拦下过。
- 前端删掉 `beforeunload` 里的 `prod_leave_request`：它拦不住关窗，反而会把会话留在冻结态
  （页面刷新后滑杆与画布手势全废）。

新增的两条命令与一条事件：

| 接口 | 作用 | 为什么需要 |
| --- | --- | --- |
| `prod_leave_poll`（`production.rs:689`） | 只回落定情况（`status`／`save`／`dirty`／`frozen`／`revision`），**不**再问一次离页 | 重复 `request_leave` 会反复冻结并每次重新等 `LEAVE_WAIT_TIMEOUT`；轮询要的是观察，不是副作用 |
| `prod_close_window`（`production.rs:701`） | 前端在"落定可走／明确放弃"后请求真正关窗 | 仍会过同一条 `CloseRequested` 拦截，那时的判定已是可放行，不存在绕过 |
| `prod-leave` 事件 | 拦截发生时把三态推给页面 | 用户点红钮是异步于 JS 的，只有 Rust 侧知道"被拦下了" |

前端（`apps/desktop/src/production.js:641` 起）新增 `state.exitIntent`（`none`／`switch`／`close`）：
`listen("prod-leave")` 把拦截转成三态提示；被拦下后按 250ms×40 轮询，落定即继续**原意图**——
退出就关窗，换图就解冻并提示可重选，不会把用户的动作丢在半路。放弃按钮文案随意图变成
「放弃并退出」／「放弃并继续」。

## 2. 顺带修掉的三个会困住用户的洞

1. **未接入存档时永远 `Waiting`**（`lumicraft-service/src/lib.rs:1169`）。
   `request_leave` 原先只看 `saved_revision >= revision`。第二个进程抢不到工作区锁时存档根本没接上，
   这条永不成立，而 `settle()` 因为队列是空的立刻为真 ⇒ 回 `Waiting`，窗口关不掉。
   现在 `queue.attached()`（`save.rs:288`）为假直接 `Free`：没有东西可等就不该把人困住。
2. **"明确放弃"被自己第二次拦下**（`lib.rs:1252`）。
   `abandon()` 清空待办后 `saved_revision` 仍落后于确认修订，再问一次离页还是 `Blocked`
   ⇒「放弃并退出」死循环。现在 `give_up_and_leave()` 记一次会话级豁免（`leave_granted`），
   `cancel_leave()`（`lib.rs:1237`）与新会话 `open()`（`lib.rs:282`）收回它。
3. **换图取消或失败后会话仍冻结**。
   `prod_leave_request` 会冻结提交。旧前端只在成功开图后复位，取消文件对话框或开图失败就把页面
   停在"既没换图也不能编辑"。现在两条路径都走 `keepCurrentSession()` → `prod_leave_cancel` →
   重新预览，对应设计 §1「换图目标不能打开时保留当前会话」。

## 3. 证据

```
$ ./scripts/check.sh
hygiene: ok / cargo fmt --check: ok / clippy --workspace --all-targets -D warnings: ok
cargo test --workspace: ok / node tests: ok（region.test.js 14 passed / 0 failed）
all gates: ok

lumicraft-core 83 | lumicraft-io 97(3 ignored) | lumicraft-service 61
edit_session 10(+2) | observation 6 | composition_pixels 5 | archive_crash 3 | matrix_e2e 12(1 ignored)
desktop-proto 8(+2) | pipeline_e2e 3(1 ignored)
```

`edit_session` 从 8→10、`desktop-proto` 从 6→8 就是本节新增的四条用例。

新增自动化用例（4 条，全部在 `./scripts/check.sh` 里跑）：

| 用例 | 断言 |
| --- | --- |
| `lumicraft-service/tests/edit_session.rs::detached_session_never_traps_the_user_on_leave` | 存档未接入 + 有未保存编辑 ⇒ `request_leave() == Free`，且会话仍处于冻结（`leave_frozen()`） |
| `…::abandoned_leave_stays_granted_until_the_user_stays` | 注入写失败 ⇒ `Blocked`；`give_up_and_leave()` 后再问 ⇒ `Free`（不再自锁）；`cancel_leave()` 后未落定的那一版重新拦住；关档后库里仍是完整的第 1 版——放弃只丢没写成的编辑，不改写已保存版本 |
| `apps/desktop/src-tauri/src/production.rs::only_a_settled_leave_verdict_allows_the_window_to_close` | 判定表：`Free`/`NoSession` ⇒ `Allow`，`Waiting`/`Blocked` ⇒ `Prevent`；`status` 词表（`waiting`/`blocked`+`code`）是前端分支依据 |
| `…::leave_poll_never_reports_free_while_dirty` | `dirty` 时轮询绝不回 `free`（否则写入在途就会被前端当成可关窗＝旧回执放行）；`Detached` 回 `free` |

## 4. 本节**没有**验的（不得当作通过）

- 真 GUI 里点红钮的实际拦截、`prod-leave` 三态在屏幕上的呈现、退出重开接回同一修订——
  需要 Release 构建 + AX 自动化，属 2.3 后续小项与 3.1／3.2 的取证。
- 快照导出（对话框会话令牌、接纳点一次性冻结、源重验、输出失败归属）见
  [08](08-export-target-and-session-binding.md)；注入旧帧／预算拒绝／输出失败的可复核证据见
  [09](09-pending-save-loop-and-injection-evidence.md)。
- 「放弃并留下」后重试无门（`retry_save` 只重放失败记录）已在
  [09](09-pending-save-loop-and-injection-evidence.md) §1 修掉，本节点当时确实未闭环。

## 5. 口径变更（收口时同步进 spec 的措辞）

- `LeaveStatus` 多了两个可放行来源：未接入存档 ⇒ `Free`；同一会话内明确放弃后的后续离页请求沿用
  该豁免，直到取消离页或换新会话。
- 桌面壳新增 `prod_leave_poll`／`prod_close_window` 命令与 `prod-leave` 事件；关窗拦截由 Rust 拥有，
  `beforeunload` 不再是离页判据。
