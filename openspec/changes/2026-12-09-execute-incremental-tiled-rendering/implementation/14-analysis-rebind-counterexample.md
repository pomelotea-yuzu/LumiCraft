# C31 · 实施摘要 14 · 分析换绑消费端反例（T12/C31-R11，2026-12-09）

## 本段做了什么

补上 C31-R11 要求的消费端判据：不只是"分析请求键正确"，还要证明"已确认且被算子消费的分析依赖变更后，暖目标块不再回送旧蒙版像素"。

- `core/tiles.rs::binding_in_key_tests`：新增 `analysis_rebind_changes_block_key_global_part`——同源同显影下，两个内容可辨的合法确认分析绑定产生不同的块键全局部分（`canonical_no_local`），同一绑定身份不变，显影键不受影响（重算应是块级而非重新显影）。
- `service/tests.rs::c31_tiled_tests`：新增 `analysis_rebind_invalidates_warm_tiles_and_consumes_new_mask`——A 绑定预热块缓存后换 B 绑定，验证未命中旧块并重算、结果等于 B 的整图参考、且与 A 像素可辨（不回送旧蒙版）。

## 判据 → 结果 → 证据

| 判据 | 结果 | 证据 |
| --- | --- | --- |
| C31-01 分析换绑令受影响块失效、消费新蒙版，不重新显影 | `pass`（合成夹具层） | 上述 core + service 两项 |
| 暖块不误用、换绑后与整图参考一致 | `pass` | `assert_pixels_eq(&b_whole, &b_tiled)` + miss 计数增长 |
| 门禁 | `pass` | `./scripts/check.sh` = `all gates: ok` |

## 在途 / 未做

- 真离线供应者的确认分析换绑由 C14 交付；这里只证消费与失效，不代签真实供给。
- T01 基准、T07 同句柄重开/重试、T10 正式入口反例、T13 资源失败定向组、T15/T16 归档仍未做。
- 不代签 C23/C32/C24。
