# 30 · T30 导出接纳与执行冻结

日期：2026-12-04。状态：**T30 完成**。B08「对话框面」的交错矩阵以服务层四条集成测试＋壳层一条单测取证；全部为既有语义的显式证据，无产品行为改动（壳层仅把会话守卫提成可测的纯函数）。

## 1. 覆盖矩阵与结论

| 判据（tasks.md T30） | 取证方式 | 结论 |
| --- | --- | --- |
| 有活跃草稿时接纳 A 的确认快照后堵住执行，再确认、撤销、切 B／重开同内容 | `accepted_a_survives_confirm_undo_switch_and_same_content_reopen`：草稿在途时接纳 → 不 `run_export` → 确认草稿 → 撤销 → `open(B)` → `open(A)` → 放行 | ✓ 成片与「重开同内容后同快照再导」**逐字节一致**；+2 EV 确认导出可区分（反证没读草稿／新值）；堵住期间第二项 `Busy`；原片摘要不变 |
| 旧目标对话框按会话拒绝 | 壳层 `export_session_guard` 单测（`service.stale.export_session`／`service.session.none`）；服务面 `stale_dialogs_and_source_aliases_are_rejected_at_acceptance`（A 的旧快照 → `service.stale.export_snapshot`） | ✓ 两层都拒；拒绝不占槽、不改修订／文档 |
| 目标／源错误按自身票据报告 | `source_and_target_errors_report_on_their_own_tickets`：接纳后改写源字节 → `io.identity.source_changed`；向已存在目标发布 → `io.publish.target_exists` | ✓ 错误均带稳定码；目标从未出现／旧目标摘要不变；无 `.lumicraft-` 残留 |
| 原片别名 | 同上 ③：硬链接指向原片 → `service.fault.target_is_source`（canonicalize + inode 双判据） | ✓ 接纳点即拒，原片摘要不变 |
| 取消交错 | `cancel_interleaving_never_touches_target_or_source`：发布前取消 → `service.cancelled.export`、无目标、无临时、槽归还；下一个任务照常发布；发布后取消 → `TooLate`，未知票 → `Unknown` | ✓ 全部有终态 |

「堵住执行」的实现：接纳后不调用 `run_export`，让任务以已接纳未执行形态经历全部状态变化再放行——这比注入延迟更直接地检验「任务票是冻结快照而非对当前状态的引用」。

## 2. 代码改动（两处，均非行为变更）

- `apps/desktop/src-tauri/src/production.rs`：`prod_export` 的会话令牌检查提成纯函数 `export_session_guard`（行为逐行等价），加单测 `stale_export_dialog_is_rejected_by_its_own_session`。
- `crates/lumicraft-service/tests/export_acceptance.rs`：新增 4 条集成测试（见上表），`sha2` 摘要用 dev-dependency 既有依赖。

## 3. 门禁

- `cargo test -p lumicraft-service --test export_acceptance`：4/4；`--lib` 78/78；`lumicraft-desktop-proto --lib` 12/12（含新单测）。
- `./scripts/check.sh` 全绿（fmt / clippy -D warnings / cargo test / Node 37 条）；`--hygiene` ok。新测试文件被标准门禁命中。

## 4. 边界

- 过程中一处测试语义修正：`target_is_source` 只判「目标 = 当前会话原片」（canonicalize 后同路径或同 inode）；指向**另一张**已打开过的图（A）的路径是合法目标，不触发该拒绝——测试初稿误用 A 的路径，已改为当前原片本身。
- 「同名／别名不覆盖既有字节」的 io 原语层证据在 `lumicraft-io/src/publish.rs` 单测（`case_alias_never_overwrites_existing_bytes` 等），本任务只补服务层交错面。
- 壳层 GUI 手工交错（真对话框 + 换图）由 T23–T31 最终构建复验统一覆盖；本任务的令牌守卫与前端 `production.js` 的 `session !== state.sessionToken` 分支一致，前端分支由该守卫单测背书。
- 真实样片（普通图 `DSC_0055.JPG`、真 RAW `_DSC3073.NEF`）在此场景无必要：判据全部是错误码、字节相等与摘要不变，不涉及像素效果；夹具足够，且 T29 已有真片导出对照。
