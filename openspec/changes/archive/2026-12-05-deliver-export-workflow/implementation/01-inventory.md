# 01 · T01 复用输入盘点

## 接纳／状态边界

| 能力 | 入口 | 复用方式 |
| --- | --- | --- |
| 会话与组 | `crates/lumicraft-service/src/lib.rs` `open/open_group/activate_photo`；`workspace.rs` `Workspace`/`WorkspaceEntry`/`MAX_GROUP_ITEMS` | 组 ID、激活代次、清单顺序与失败项直接取自 `Workspace`；C11 只读不改组 |
| 确认快照 | `lib.rs::snapshot_of_confirmed`（读 `ledger.confirmed()`，不读 `committed` 缓存／草稿／试用） | 当前项在接纳锁内调用同一函数；非当前项复用 `lumicraft_io::snapshot_with_document` |
| 查档 | `archive.rs::lookup_isolated`（只读、坏档不封库）与 `SourceBinding` | 非当前项在同一只读事务内取原始行，探源后逐项复用 `lookup_policy` 的解释路径 |
| 源准备 | `lib.rs::prepare_source`（规范路径＋摘要＋会话租约，不改状态） | 每项执行前重验；准备票只留 `SourceRef` 与路径，不留会话 |
| 预算 | `budget.rs` `BudgetKind::{Source,Work,Encode,ExportSlot}`；`ResourceBudget::estimate_work_bytes` | Full 行带预算沿用；Fit 用 `lumicraft_core::target_temp_bytes` 与 `lease_source_scratch` |
| 单张执行 | `lib.rs::export_inner` + `stream_png`/`frame_rgb8`/`write_*_export` + `Staged` | 抽成共用执行器，按 `OutputSize` 走 Full 行带或 Fit 共享 `execute_plan_with_stages` |
| 安全发布 | `lumicraft-io::publish.rs::Staged`（create_new→write→sync→hard_link→remove；同名/别名不覆盖；Drop 清临时） | 目标分配只定名字，最终裁决仍走 `Staged::publish` |
| 调度参照 | `crates/lumicraft-service/src/sync.rs` `ActiveSync`/`SyncBatch`/`sync_begin`/`sync_drive`/`sync_stop`/`sync_status` | C11 沿用单槽＋代次＋可查询结果形状，但**不占用同步目标锁** |
| 单张导出门 | `export.rs::ExportGate` | 保留旧单张入口供既有测试；批次走新的唯一槽 |

## 输出规格

- `RenderTarget::Full` → `plan.output_extent(source)` 为构图 O 网格；`RenderTarget::Fit { w, h }` → `lumicraft_core::exec::target_extent` 给出实际输出，`execute_plan_with_stages` 已实现等比不放大。
- `OutputFormat::{Png,Jpeg}` 沿用 `extension()` 与 `alpha()`；新增 `OutputSize::{Original,Fit2048}` 只做长边 2048 方框，后端拒其它值。
- 计划身份由 `RenderPlan::compile(&snapshot, target)` 给出；target 进 `plan_id`。

## 混合输入（不新增样片矩阵）

- 普通图：`crates/lumicraft-service/tests/support/ramp.rs::ramp_png`（合成 8×8～若干尺寸）。
- 许可 RAW：`datasets/raw-samples/_DSC3073.NEF`（`c08_raw_quality.rs` / `c05_restart_roundtrip.rs` 已用的同一份），测试以 `#[ignore]` 或环境变量 `C11_RAW` 承接，不新建清单。
- 旧档：`archive.rs` 单测中 legacy schema fixture（schema 1/2/3）的建法；C11 只复用迁读结果，不重跑 C04/C05 历史矩阵。
- 真 Release 走查：由交付方用本机 `artifacts/c09-verification/group/` 这类已有混合组，不灌入新样片。

## 测试入口

- 服务：`cargo test -p lumicraft-service --test c11_export_workflow`（新增）。
- 门禁：`./scripts/check.sh`（新增 Node 用例登记到 `scripts/check.sh` 的 node 列表）。
- 前端：`apps/desktop/src/export_ui.test.js`（新增纯函数测试）。
