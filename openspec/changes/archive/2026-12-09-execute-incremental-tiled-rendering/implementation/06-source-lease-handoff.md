# C31 · 实施摘要 06 · 输入租约同句柄接线（2026-12-09）

## 本段做了什么

- io 新增 `ReadOnlyInput::read_from(file, bound)`：在**已打开的单一句柄**内按调用方已租的额度限读并算身份，不再另开路径。
- `session_flow::prepare_source` 改为：`File::open` → 同句柄 metadata 取长度上界 → 超硬上限先拒 → 先租 `Source` 额度 → `read_from` 同句柄限读。消除"按 metadata 预占、再按路径另开句柄读取"之间文件被替换／增长而超租的窗口（C31-R03/R07）。
- 单测 2/2：同句柄读入与 `open` 身份一致、零额度与超额拒绝。

## 判据 → 结果 → 证据

| 判据 | 结果 | 证据 |
| --- | --- | --- |
| T07 同句柄取上界→先租→限读 | `pass`（初开路径） | `input.rs::tests::read_from_*` 2/2；`prepare_source` 改造 |
| 门禁（打开路径无回归） | `pass` | `./scripts/check.sh` = `all gates: ok` |

## 在途

- T07 未覆盖执行重开与两种同票重试（`export_exec`／`batch_export`），仍走原入口；这些需与冻结票一起接线。
- 工作图解码前持租并移交（`working_for` 的 `_scratch`→量化持有链）属 T07/T08 剩余部分，未做。
- `render_tiled` 仍未接正式路径，C31-01～04 不据此判定。
