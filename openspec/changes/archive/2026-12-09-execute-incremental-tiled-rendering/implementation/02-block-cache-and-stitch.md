# C31 · 实施摘要 02 · 有界块缓存与像素等价证据（2026-12-09）

## 本段做了什么

- 新增 `lumicraft-service/src/block_cache.rs`（T05）：`BlockCache` 按 `WorkKey` **完整依赖**判等（`kind`＋`dependencies`），摘要只作分桶索引；LRU 驱逐、容量/命中/未命中/驱逐/驻留/跳过计数；`CachedBlock` 持有 `BudgetLease`，驱逐只移除缓存引用，租约随最后持有者归还。与 `WorkCache`（显影工作图）分工，共用 `Work` 分项预算，不另建全局账本。
- 新增 `lumicraft-core/tests/c31_tile_stitch.rs`（T06/C31-02 红线）：以整图 `execute_plan(Full)` 为独立参考，逐块 `Region` 执行后拼回，验证 **RGBA8 逐位相等**。覆盖：直角 Full 两种块尺寸（16×16、13×11）、点算子激活、局部增益（权重场按源像素中心），以及细转 + 内接裁框（120°×0.1）。

## 关键结论

- **像素等价已证**：细转路径逐块反投各自按 footprint 取 taps，拼接仍逐位相等（`max_diff=0`、`diff_pixels=0`）。因此块级执行在像素上可安全用于所有构图路径；接入时仍需按 `WorkKey` 正确区分采样格与块位置，避免误命中。
- **未接入**：`BlockCache` 与块拼接目前只有单元测试消费者，未接到 `render`／`execute` 正式分派点。T02–T06 不勾选完成，C31-01～04 不据此判定。

## 判据 → 结果 → 证据

| 判据 | 结果 | 证据 |
| --- | --- | --- |
| T05 完整依赖判等的块缓存 | `pass`（数据结构层） | `block_cache.rs` 5/5：`hit_requires_full_dependency_not_just_digest`、`digest_collision_still_compares_full_dependency`、`distinct_kinds_do_not_collide`、`oversized_block_is_not_resident_but_keeps_pixels_and_lease`、`eviction_reclaims_residency_but_holder_keeps_lease` |
| T06 块拼接不改成像 | `pass`（像素层） | `c31_tile_stitch.rs` 5/5：直角/点算子/局部/细转逐位相等 + 块签名 |

门禁：`cargo fmt`、`cargo clippy -p lumicraft-core --all-targets -D warnings`、`cargo clippy -p lumicraft-service --lib -D warnings`、`./scripts/check.sh` = `all gates: ok`。

## 在途与下一段

- T01 旧路径基准未采；C31-03 的结构收益、C31-01 的重算统计需接入后对照锁定基准判定。
- 下一段把块缓存接到正式 `render`／`execute`，并连同 T07–T11 完成租约移交、分配前预算、取消映射与正式入口接线；之后合跑 T12–T13 定向验证、T14 一次 Release GUI、T15 门禁与交付、T16 合并归档。
- 保持像素语义、不改参数 key／色域／顺序／存档；不代签 C23／C32／C24。
