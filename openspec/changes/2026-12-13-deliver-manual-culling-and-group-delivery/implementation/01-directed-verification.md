# C22 · T10 定向验证记录（2026-12-13）

## 范围

只覆盖本 Change 新增/窄修的接缝；不重演 C09–C11／UI03／C26 的全套矩阵与像素证据。
全量门禁按用户要求留到 T13 一次执行。

## 代码落点

- 工作区星标真值：`workspace.rs`（`OpenSource` / `Workspace.stars` / `star_generation` / `set_star`）、`session_flow.rs`（`open_group_with_source` / `set_workspace_star`）。
- 双源比较：`compare_flow.rs`（`CompareView` 逐侧 session + 合成/景深附件、`compare_open_photos` 严格读档、`compare_frame` 完整绑定）。
- 星标出票：`batch_export.rs`（`ExportScope::Stars`）、`export_manifest.rs`（代次钉住 + 准备时不可读行）、`batch_export/accept.rs`（范围种类/代次核验、冻结失效整单拒绝）。
- 退出守门：`exit_flow.rs`（统一退出意图状态机）、`batch_export/drive.rs`（领取/停止同界仲裁、领取后停止不再执行）、`export_exec.rs`（持久意图后、链接前发布门）、Tauri `production/exit.rs` + `on_window_event` + `RunEvent::ExitRequested`。
- 桌面：`workspace_ui.js` / `workspace_view.js` / `production.js`（星标照片条/网格/双图比较）、`export_ui.js` / `export_controller.js`（导出星标）、`exit_controller.js`（退出确认）、`photo_compare.js`（双图选取）。

## 定向测试结果（本轮）

| 集合 | 结果 |
| --- | --- |
| `workspace_ui` / `photo_compare` / `export_ui` / `export_controller` / `exit_controller`（node） | 33/33 pass |
| `c22_manual_culling`（Rust 集成） | 6/6 pass |
| `ui03_contracts`（Rust 回归） | 8/8 pass |
| `fix05_tests::c22_05_stop_after_claim_before_execute_never_publishes` | 1/1 pass |
| `c26_variants`（同图比较回归） | 4/4 pass |
| `cargo check -p lumicraft-service -p lumicraft-desktop-proto` | Finished，无错误 |

## 判据对应

- C22-01：`c22_01_files_source_initializes_stars…`、`c22_01_star_mutation_is_generation_guarded`、workspace UI 星标/勾选独立与过期回执测试。
- C22-03：`c22_03_star_manifest_binds_generation_and_scope_kind`、export_ui 星标范围与代次过期测试、UI03 混合清单既有回归。
- C22-04：`c22_04_compare_two_photos_is_independent_of_variant_compare`、photo_compare 选取纯逻辑测试；C26 同图比较未回归。
- C22-05：`exit_flow` 仲裁测试、`c22_05_stop_after_claim…` 领取后停止、exit_controller 代次测试。

## 仍待 T11/T12/T13

- Release 同构建选片→比较→星标出片主串（T11）与两个原生退出短分支（T12）尚未跑；以真机证据为准，未命中在办交叠照实记录，不用空闲退出代签。
- 全量 `./scripts/check.sh`（T13）尚未执行。

## T13 全量门禁（2026-12-13 末）

`./scripts/check.sh` → `all gates: ok`（fmt、clippy `-D warnings`、cargo test、205 node tests 全过）。门禁期间按 clippy 反馈修正：`ExportScope::Stars` 穷举补支（br02）、`bool_to_int_with_if`、`assert_is_empty`、let-else、doc backticks 等纯风格项，无产品行为变化；最终 Release 二进制 sha `0441e780…6b` 与 T11 证据一致。
