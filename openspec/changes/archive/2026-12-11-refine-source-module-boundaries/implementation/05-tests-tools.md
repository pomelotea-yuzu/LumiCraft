# T05 · 测试与工具批

## 入口与发现

- `cargo metadata --locked --offline --no-deps --format-version 1` 的目标清单在 `artifacts/refactor-verification/discovery/cargo-metadata.json`。
- `collect.sh baseline` / `collect.sh final` 分别冻结 144 个发现文件（三个 crate 的 lib 与全部集成 target，默认与 `--ignored` 各一份），均在 `artifacts/refactor-verification/discovery/{baseline,final}/`，两次 `discovery fail=0`。
- 一对一对比：除 `lumicraft-service --test frame_accounting` 的 `frame_lease_rehold_releases_previous_lease` 改名为 `frame_lease_rehold_keeps_original_lease` 外，其余 Cargo 用例全名、默认/忽略属性与 target 完全一致；无新增忽略，无放宽断言。
- Node 门禁文件集合从 27 个增至 29 个（新增 `leave_controller.test.js`、`task_controller.test.js`），已同步 `scripts/check.sh`；新增三例均通过。

## 探针与工具复跑

`artifacts/refactor-verification/probes-t05.log`：

| 入口 | 结果 |
| --- | --- |
| `cargo test -p lumicraft-core --lib synthetic_probe` | 2 passed |
| `cargo test -p lumicraft-service --lib archive::tests::barrier_writes_inside_transaction_and_survives_killed_commit -- --exact` | 1 passed |
| `cargo test -p lumicraft-service --test c32_publish_journal` | 6 passed（含崩溃点与无注入正例） |
| `cargo run --locked -p lumicraft-core --release --example c31_t01_baseline -- 641 479 120` | JSON：`old_processed_write_bytes=6492048`、`new_processed_write_bytes=4259424`、`peak_saved_bytes=2332672` |
| `rustc -O scripts/probes/atomic_publish.rs -o /tmp/refactor_atomic_publish && /tmp/refactor_atomic_publish` | 全 PASS |
| `swiftc scripts/probes/colorpath.swift -o /tmp/refactor_colorpath` | rc=0（仅既有 deprecated 警告） |

## 候选清单结论（26 项）

拆分：`desktop/production.js`、`production.html`（仅样式）、`service/lib.rs`、`batch_export.rs`、`skin.rs`、`makeup.rs`、`archive.rs`+`archive/variants.rs`（仅迁移/建表）、`core/plan.rs`、`core/neighborhood.rs`、`io/decode.rs`（仅同文件测试）、`core/exec.rs`（仅纯取样）。

保留并记理由：`service/gesture.rs`、`save.rs`（单一状态所有者）；`core/document.rs`、`geometry.rs`、`tiles.rs`、`local.rs`、`warp.rs`（兼容/坐标/读集/合成/形变公式内聚）；五处按契约分组的既有测试入口与两个长集成测试（完整场景，拆开反而丢失证据链）；`scripts/`、`tools/`、`fixtures/tools/`、`.githooks/`、本机 `artifacts/` 验证脚本（无必拆对象，证据不搬家）。

## 边界

- 历史路径、夹具与归档输出未改；不把编译成功当作探针通过，也不把几何 example 当作计费见证。
