# C31 · 实施摘要 11 · 合法缩块与分配前计费（T09，2026-12-09）

## 本段做了什么

- `core/tiles.rs`：新增合法块尺寸阶梯 `tile_size_ladder()`（256→128→64→32）与下界 `MIN_TILE_WIDTH/HEIGHT`、有界字节换算 `tile_output_bytes()`（D2/T09）。
- `service/budget.rs`：`ResourceBudget` 新增只读 `available(kind)` 和 `limit(kind)`，供驱逐后按**实际**退租复核，而非看缓存声明值（D3/T09）。
- `service/block_cache.rs`：`insert` 改为分配前先租 Work、再把同一租约随块移交；新增 `insert_with_lease()` 与内部 `resident()`，执行期预租和缓存驻留不再双重计费（D3/R14）。
- `service/lib.rs`：`render_tiled` 的"工作图超缓存上限直接回退整图"改为 `choose_tile_size()`：默认档放不下时，先驱逐块缓存自身驻留并按实际退租复核，再逐级缩到合法小块；每块执行前预租块输出额度、成功后移交缓存。连最小合法块都放不下时回退整图（低额度下更省，保住 BR03 用例），必要缓冲放不下的明确诊断仍由整图 `_scratch` 预租给出。
- `service/tests.rs`：C31 定向组 7→10，新增默认档保持、逐级缩块与无解回退、缩块拼接逐位相等且租约不双重计费三项。

## 判据 → 结果 → 证据

| 判据 | 结果 | 证据 |
| --- | --- | --- |
| C31-03 第一档：默认块放不下但合法小块可用时，分配前选更小合法工作单元且像素不变 | `pass`（合成夹具层） | `tile_size_shrinks_then_falls_back_without_illegal_block`、`shrunk_tiles_stitch_equal_and_lease_not_double_counted`（与整图逐位相等） |
| C31-04 分配前计费、不双重计费、末持有者退租 | `pass`（合成夹具层） | `shrunk_tiles_stitch_equal_and_lease_not_double_counted`（Work 占用进出平衡）；`block_cache` 既有驱逐屏障 |
| 低额度回退不误拒 | `pass` | `br03_03_budget_refuses_mask_before_provider_allocation` 及全量 BR03 组 |
| 门禁 | `pass` | `./scripts/check.sh` = `all gates: ok`（109 JS + 全量 Rust） |

## 在途 / 未做

- T01 旧路径读写/分配基准仍未采：C31-03 的"结构收益降低"与"实际读量"需在锁定基准后才能判定，本段只交付缩块机制与正确性。
- T07 尾段（执行重开与两种同票重试的同句柄限读、工作图持租移交到量化/编码）、T08 尾段（跨层消费回执，提案要求停下确认）、T10 尾段（并排/兼容单张/冻结正式入口反例）、T12/T13 定向组、T15/T16 交付归档仍未做。
- 本段不改对外 API、帧格式、像素语义或预算上限；不代签 C23/C32/C24。
