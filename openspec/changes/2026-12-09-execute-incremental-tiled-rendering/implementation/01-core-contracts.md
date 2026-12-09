# C31 · 实施摘要 01 · core 执行契约基础（2026-12-09）

## 本段做了什么

新增 `lumicraft-core/src/tiles.rs`，把 C30 的 `StepContract` 足迹描述接到可验证的计算层，不改任何像素求值：

- `TileGrid`：目标网格固定锚点块，列／行从网格原点算，交付窗口只选择相交块（`covering`），不移动块边界。
- `tile_grid_for`：100%／Full 域取成片 O 格（构图换宽高随之变化），Fit 域取整张 Fit 输出格。
- `input_footprint_for`：目标块反查源 S 足迹。直角（含四分之一转）用 `exact_source_footprint` 精确整数反查**不外扩 taps**；细转用 `FrameGeometry::source_footprint` 的 ±1 保守足迹覆盖双线性所有 taps；活跃邻域按半径和上界外扩并裁到源边；`conservative=true` 时扩大到全域。
- `WorkKey`：判等与哈希只看 `kind`＋完整 `dependencies`，短摘要 `index()` 只作索引。
- `prefix_dependencies`（在 `LocalLut`／`Framing` 处截断，保证 LUT 强度改动不击穿前缀）、`target_dependencies`、`stroke_footprint`（有序笔画＋擦除＋人物覆盖的真实足迹）、`tile_signature`（尺寸／块边界／构图相位进键）。
- `StepContract::canonical()`：契约的完整规范串，供完整依赖判等使用。
- 在 `lib.rs` 注册模块与公开导出。

## 判据 → 结果 → 证据

| 判据 | 结果 | 证据 |
| --- | --- | --- |
| T02 完整依赖判等（短摘要不代等） | 契约层 `pass` | `tiles.rs::tests::work_key_equality_uses_full_dependencies_not_digest`；`tests/c31_tiles.rs::work_key_index_is_not_equality` |
| T02 LUT 强度不击穿上游前缀 | 契约层 `pass` | `tiles.rs::tests::prefix_dependencies_stop_at_lut_so_strength_does_not_bite_upstream` |
| T03 直角精确足迹／细转 taps 上界／halo／Fit 相位／O 格 | `pass` | `tests/c31_tiles.rs` 7/7（详见下） |
| T04 有序笔画增删擦除换映射不留旧边 | 契约层 `pass` | `tiles.rs::tests::stroke_footprint_changes_on_edit_erase_and_removal`、`stroke_footprint_keeps_order_and_ignores_offscreen` |

`tests/c31_tiles.rs` 7 项：`neutral_region_footprint_is_exactly_the_tile`、`halo_expands_footprint_and_clips_at_source_edge`、`unknown_dependency_uses_whole_source`、`rotated_footprint_covers_taps_without_source_edge`、`fit_uses_full_grid_phase_independent_of_window`、`tile_grid_100pct_is_output_grid_not_source`、`work_key_index_is_not_equality`。

门禁：`cargo fmt`、`cargo clippy -p lumicraft-core --all-targets -D warnings`、`cargo test -p lumicraft-core`、`./scripts/check.sh` = `all gates: ok`。

## 未测／在途

- 契约目前只有计算与测试消费者，**未接入** `render`／`working_for`／`execute` 实际缓存与分派点。T02／T03／T04 不勾选完成，C31-01～04 不据此判定。
- T01 旧路径读／写／分配基准尚未采集；C31-03 的结构收益（可避免中间写入减少）需接入后对照锁定基准才能判定。
- 下一段：接入正式执行路径（有界块复用入口 T05、块内求值 T06）、补 T07–T11 租约与正式入口，再合跑 T12–T13 定向验证。
- 保持像素语义、不改参数 key／色域／顺序／存档；不代签 C23／C32／C24。
