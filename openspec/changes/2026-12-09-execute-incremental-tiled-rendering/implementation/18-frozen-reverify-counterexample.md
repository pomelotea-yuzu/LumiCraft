# C31 · 实施摘要 18 · 冻结票换源反例（T10/C31-R06，2026-12-09）

## 本段做了什么

补上 T10 的冻结票反例判据（C31-R06）：即使块缓存与工作图都已预热且缓存可命中，冻结票执行也必须先从句柄重验原片，源变了就拒绝，不能用暖块/暖工作图绕过。

- `service/tests.rs::c31_tiled_tests`：新增 `frozen_execution_reverifies_source_even_with_warm_tiles`。
  - 冻结一张票（从会话取源身份与计划身份，目标独立路径）；
  - 先在票的源上预热工作图与块缓存，确认 `block_cache_stats().inserts > 0`；
  - 同长度换源（仅像素不同，同尺寸同 PNG 结构），执行 `execute_frozen`；
  - 断言 `io.identity.source_changed`、目标成片不存在、票的 `plan_id` 未变。

这条反例接在上一段 `reopen_verified` 单一句柄限读接缝之后：冻结执行用票的 `path` 重开核验，天然不消费当前工作区状态。

## 判据 → 结果 → 证据

| 判据 | 结果 | 证据 |
| --- | --- | --- |
| C31-01/C31-R06 缓存命中不得绕过冻结票原片重验 | `pass` | `frozen_execution_reverifies_source_even_with_warm_tiles`：暖块存在下换源仍被拒、不发布 |
| 换源失败不改票、不改终态 | `pass` | 断言 `frozen.plan_id` 不变、无成片 |
| 门禁 | `pass` | `./scripts/check.sh` = `all gates: ok` |

## 在途 / 未做

- T10 剩余（正式入口块路径真正接入）：并排、兼容单张、冻结 Original/Fit2048 的写出仍走既有分带/整图路径，未改；把 `render_tiled` 接到分带写出会物化整图、抬高峰值，Fit 是面积平均不能拼块，需专门段配合像素反例处理。本段只补反例，不改写出语义。
- T08 进程级隔离（真机）、T11/T12/T13 其余、T15/T16 归档仍未做。
- 本段不改对外 API、帧格式、像素语义或票据规则；不代签 C23/C32/C24。
