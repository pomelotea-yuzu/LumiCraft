# C31 · 实施摘要 16 · C32 接续的工作集/计费/回收诊断接口（T09 尾段，2026-12-09）

## 本段做了什么

补上 T09 尾段"向 C32 暴露单次执行工作集、计费及回收边界，不新增调度状态"（D4）。此前 `budget_snapshot()`／`cache_stats()`／`trace_summary()` 已公开，但准确目标块缓存的统计（`hits/misses/evictions/bytes`）没有任何对外访问器，且三者分散、C32 需逐个拼接。

- `service/lib.rs`：
  - re-export `BlockCacheStats as TileCacheStats`；
  - 新增 `block_cache_stats()` 访问器（补齐唯一硬缺口）；
  - 新增只读聚合结构 `ExecutionBudgetView { budget, work_cache, tile_cache, stages }` 与 `execution_budget()` 访问器，把分项账本、显影工作图缓存、目标块缓存和阶段检查点汇到一处。
- 全程只读快照：不新增状态字段、不改任何预算上限、不调度跨任务配额。C32 未来只在这一份账本上决定准入。

## 判据 → 结果 → 证据

| 判据 | 结果 | 证据 |
| --- | --- | --- |
| C31-04 向 C32 提供工作集/计费/回收接口，不新增调度状态 | `pass` | `ExecutionBudgetView` + `execution_budget()`；纯快照，无新状态/无配额调度 |
| 目标块缓存统计可观测（此前缺失） | `pass` | `block_cache_stats()`；`execution_budget_aggregates_live_ledger_without_side_effects` 断言 `tile_cache.inserts > 0` |
| 聚合视图与既有访问器一致且无副作用 | `pass` | 测试逐字段比对 `budget_snapshot`/`cache_stats`/`block_cache_stats`/`trace_summary`，两次读取完全相等 |
| 门禁 | `pass` | `./scripts/check.sh` = `all gates: ok` |

## 在途 / 未做

- T10 尾段（并排/兼容单张、冻结 Original/Fit2048 的块路径接入）：仍需专门一段配合像素反例处理——把 `render_tiled` 接到分带写出会物化整图、改变峰值口径；Fit 是面积平均采样，`render_tiled` 对它返回 `None`，不能拼块。本段不改任何正式写出路径。
- T01 基准、T08 进程级隔离/恢复（真机）、T11/T12/T13 定向组、T15/T16 交付归档仍未做。
- 本段不改对外成像 API 语义（仅新增诊断访问器）、不改帧格式、像素语义、预算上限或票据规则；不代签 C23/C32/C24。
