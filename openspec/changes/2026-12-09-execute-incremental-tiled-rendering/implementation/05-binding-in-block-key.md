# C31 · 实施摘要 05 · 块键纳入绑定（2026-12-09）

## 修复的问题

第四段的 `canonical_without_local()` 基于快照，只清局部选区，**丢失** `ImageRecipe` 编译时追加的分析／人物／复合／LUT 绑定。结果：拖 LUT 强度或换分析绑定不改变块键，会命中旧块，违反 C31-01。

## 改法

- `ImageRecipe` 新增 `canonical_no_local` 字段：在 `of()` 里与 `canonical` 同源构造，基础串用 `snapshot.canonical_without_local()`，再追加同样的四类绑定。
- 暴露 `canonical_no_local()`，`target_dependencies` 以它作块键全局部分。
- 回归：同一张表强度 40 vs 80 的配方身份不同；同强度相同。

## 判据 → 结果 → 证据

| 判据 | 结果 | 证据 |
| --- | --- | --- |
| C31-01 拖 LUT 强度使块失效 | `pass` | `tiles.rs::binding_in_key_tests::lut_strength_changes_block_key_global_part` |
| C31-01 局部笔画只失效相交块 | 保持 | `region_invalidation_tests::only_intersecting_block_signature_changes_on_brush_edit` |

门禁：`cargo fmt`、`./scripts/check.sh` = `all gates: ok`。

## 在途

同第三、四段：`render_tiled` 未接正式路径，T02–T06 不勾选，C31-01～04 不据此判定。
