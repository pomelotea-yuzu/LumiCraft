# C31 · 实施摘要 07 · 正式 render 接入（2026-12-09）

## 本段做了什么

- `EditorService::render` 正式接入块复用：Full/Region 目标走 `render_tiled`，Fit 回退整图。原片重验、expected_plan 票门与冻结票校验都在 render 之前完成，块键只从这份票内 plan 派生，不读当前工作区。
- `BlockCache::max_bytes()` 暴露驻留上限；`render_tiled` 在工作图字节数超过块缓存上限时回退整图（D1「预算紧时可不缓存」）。修复 BR03 低额度用例：块缓存的临时租约不再挤掉必要执行额度。
- T09：`From<ExecError>` 把 `ExecError::Cancelled` 映到 `ServiceError::Cancelled("exec")`，冻结批项按 Cancelled 终态释放票，不再误判 Failed；真实执行错误仍为 Exec。

## 判据 → 结果 → 证据

| 判据 | 结果 | 证据 |
| --- | --- | --- |
| T10 正式入口接块复用、像素不变 | `pass` | 既有全量测试（含 C30/BR01/C13/C14 像素与票门）无回归；`./scripts/check.sh` 全绿 |
| C31-R06 不同配方不误命中 | `pass` | `c31_tiled_tests::changed_recipe_does_not_hit_stale_tiles`：A 预热后 B 必须未命中、输出等于 B 整图参考、像素不同 |
| T09 取消映射 | `pass` | `error::tests::exec_cancelled_maps_to_formal_cancelled`；既有 batch_export 取消测试无回归 |
| 低预算不挤占执行额度 | `pass` | BR03 `br03_03_budget_refuses_mask_before_provider_allocation` 恢复通过 |

## 在途

- T08 帧/IPC/编码缓冲的分配前计费、T11 LUT/确认覆盖/分析代理的单次计费尚未做。
- T01 旧路径基准未采；C31-03 的结构收益、C31-01 的重算统计需对照基准判定。
- T14 一次 Release GUI、T12/T13 定向组、T15 门禁交付、T16 归档未做。
- C31-01～04 判据尚未全部勾选；不代签 C23/C32/C24。
