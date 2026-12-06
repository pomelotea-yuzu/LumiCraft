# BR02 · 实施与验收记录

2026-12-06。T01–T10 全部完成；五个判据 BR02-01～05 全部 `pass`。证据来自同一构建的自动化，不重跑历史 RAW／格式／GUI 矩阵，也不把 C13 未做的真实导入算作通过。

## 判据逐项

| 判据 | 结果 | 命令与证据 |
| --- | --- | --- |
| BR02-01 预览只接受校验等价的资源 | `pass` | `cargo test -p lumicraft-service --test br02_external_inputs preview_binds -- --nocapture`：原表示逐像素等于 `tests/support/br02_inputs.rs::expected_rgba` 独立参考；换轴序＋大端第二表示逐像素相同、原字节摘要不同、身份相同；同名异内容／缺失／解释 99 分别明确失败；解释 1→2 与引用内容变化各改成像／计划身份而 `develop_key` 不变；屏障交错里新失败请求先返回，慢旧请求不得票据，之后有效请求成功。 |
| BR02-02 接纳之后切换来源不改变成片 | `pass` | `cargo test -p lumicraft-service --test br02_external_inputs accepted_export -- --nocapture`：三项小批分别用基准表、另一确认表与缺失候选；接纳后换源、改当前确认，A/B 的 Full PNG 独立读回逐像素等于各自同构建参考，C 的接纳回执与终态回执一致、无派工、无成片，邻项继续。 |
| BR02-03 在办与终态重试仍使用原票 | `pass` | `cargo test -p lumicraft-service --test br02_external_inputs retries_keep -- --nocapture`：发布冲突触发在办重试；主屏障外的唯一驱动线程继续执行原票，同名异内容替换不影响像素，定位调用数不增。终态同名异内容明确失败且不改原回执；可验证第二表示恢复后，只重试该失败项，像素与初次确认一致，输出目录按 C11 规则更换。 |
| BR02-04 小额度下失败、停止与清理有界 | `pass` | `cargo test -p lumicraft-service --test br02_external_inputs small_budget -- --nocapture`：`max_external_bytes=3×表长` 时单项可接纳、第三项在解码分配前拒绝；探针 5 次（两项各两次，第三项仅原字节一次），峰值含重叠、单项完成即降、终态归零；非法维度零分配、损坏候选只申请一次；停止后未运行项不发布、已发布项不回滚，同预算可再接纳。 |
| BR02-05 无引用旧档仍可继续编辑与导出 | `pass` | `cargo test -p lumicraft-service --test br02_external_inputs no_reference -- --nocapture`：先让带提供者的服务资源请求失败，再在无提供者服务打开同一合成源；`external_refs` 为空、`imaging_id`/`plan_id`/`develop_key` 与同输入 V1 路径一致、像素等于无效果基线；预览、出片、确认保存与重开通过，无资源租约。 |

## 门禁

- `./scripts/check.sh`：`hygiene: ok`、`fmt: ok`、全 workspace clippy/test 通过、node 93/93，末行 `all gates: ok`。
- 新自动化集中在 `crates/lumicraft-service/tests/br02_external_inputs.rs` 与两份 `tests/support/br02_*.rs`；5 条测试全通过，未使用 `ignore`。
- 既有 C11／BR01 测试随全量门禁复跑，无回归。

## 接缝位置（给 C13）

- 引用／规范表／绑定类型：`crates/lumicraft-core/src/external.rs`；`ImagingSnapshot.external_refs` 与 `RenderPlan::compile_with_inputs` 在 `plan.rs`，步骤在 `SampleStage::apply_color`（`exec.rs`）。
- 定位、限量读取、解码核对与租约：`crates/lumicraft-service/src/external.rs`；`BudgetKind::External` 在 `budget.rs`。
- 预览登记／锁外准备／入队复核：`EditorService::prepare_preview_inputs`（`lib.rs`）与 `PreviewGate::{begin_prepare,finish_prepare}`（`preview.rs`）。
- 冻结、逐项派工、在办／终态重试：`batch_export.rs`（`ExportTicket.inputs`、`export_begin`、`export_drive`、`export_retry`、`retry_retired`、`RetiredTicket`）。

## 已知边界

- 只验证一类有限 `f32` 合成样点表与两个受支持解释；不做 `.cube`／图集编解码、真实颜色域、格式适配、资源目录、导入界面、持久化引用或旧档迁移，全部留给 C13。
- 测试接线 `set_external_provider_for_test` 只在隔离测试安装；桌面重试接线、真实 GUI、RAW 与跨构建 PNG 对照不在本 Change，历史未测项不改判。
- 表字节用 FNV-1a 长度前缀摘要作可对照身份，不承诺抗碰撞；这与项目既有 `digest` 口径一致。
