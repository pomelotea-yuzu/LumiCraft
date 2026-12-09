# C31 · 实施摘要 04 · 局部失效粒度（2026-12-09）

## 修复的问题

第三段块键用整个 `plan_id`（含全部局部选区），导致改一笔会让**所有**块键变化并全部失效，违反 C31-01「局部变化只失效受影响块」。

## 改法

- `ImagingSnapshot::canonical_without_local()`：清空 `local_regions` 后的规范身份，作为块键的全局部分（源／显影／调色／LUT／曲线／混色／构图／外部引用仍在）。它只是成像语义身份，不替代方案／修订或冻结票校验。
- `region_local_signature(plan, tile_source, source)`：只保留与块源足迹相交的 Brush／Person 笔画与渐变／径向选区，生成签名。笔画按 bbox 相交筛选；人物覆盖视为与任意块相交并带 object_id；渐变／径向按包围盒相交并带选区参数。
- `target_dependencies` 改用上述两者组合（不再用 `plan_id`），上游仍是完整规范依赖、`geom` 相位独立进键。
- `render_tiled` 在每块先用 `input_footprint_for` 算足迹，再据此算该块的 `region_local_signature`。

## 判据 → 结果 → 证据

| 判据 | 结果 | 证据 |
| --- | --- | --- |
| T04/C31-01 改一笔只失效相交块 | `pass` | `tiles.rs::region_invalidation_tests::only_intersecting_block_signature_changes_on_brush_edit`：笔画从近块移到远块后，近／远块签名各自变化，第三块恒为 `none`；两案 `canonical_without_local()` 相等 |
| T02 短摘要不代等、上游完整依赖 | 保持 | `work_key_equality_uses_full_dependencies_not_just_digest` 等既有测试 |

门禁：`cargo fmt`、`cargo clippy --workspace --all-targets -D warnings`、`./scripts/check.sh` = `all gates: ok`。

## 在途

同第三段：`render_tiled` 只有测试消费者，未接正式 `render`／预览／冻结出片。接入仍须连同 T07–T11 与冻结票反例一起做。C31-01～04 不据此判定。
