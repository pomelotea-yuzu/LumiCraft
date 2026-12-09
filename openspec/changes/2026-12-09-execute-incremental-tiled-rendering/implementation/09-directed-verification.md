# C31 · 实施摘要 09 · 依赖与像素定向组（2026-12-09）

## 本段做了什么

`tests.rs::c31_tiled_tests` 增至 7 项，覆盖 C31-01/C31-02 的可自动化部分：

- `tiled_full_matches_whole_and_warm_hits`：块拼接 == 整图、暖态命中。
- `tiled_region_matches_whole_window`：100% Region 拼接 == 整图窗口。
- `changed_recipe_does_not_hit_stale_tiles`：A 预热→B 换配方必须未命中、像素不同、等于 B 整图参考（C31-R06）。
- `eviction_forces_recompute_with_identical_pixels`：驱逐后重算、像素一致、统计重执行。
- `fit_target_falls_back_to_none`、`cancel_before_tiles_returns_cancelled`。

core 侧 `c31_tile_stitch`（5/5）覆盖直角/点算子/局部/细转逐位相等与块签名；`tiles.rs` 单测覆盖失效粒度与 LUT 强度进键。

## 判据 → 结果 → 证据

| 判据 | 结果 | 证据 |
| --- | --- | --- |
| C31-01 下游改不击穿上游、真变化失效 | `pass`（合成夹具层） | 上述 7 项 + `tiles.rs` 失效粒度测试 |
| C31-02 同目标整图参考一致 | `pass`（像素层） | `c31_tile_stitch` 5/5 逐位相等 |
| 门禁 | `pass` | `./scripts/check.sh` = `all gates: ok` |

## 在途 / 未做

- T01 旧路径实际读／写／分配基准未采；C31-03 的结构收益（可避免中间写入减少、峰值下降）需锁定基准后判定。
- T13 资源与失败定向组（同票出片、租约移交、冷加载、驱逐仍持有、迟到/未应答封包、冻结批项取消失败）未做。
- T14 一次正式 Release GUI 主路径未做：需构建 Release `.app` 并用隔离数据根跑 AX 自动化（C14 脚本可复用）。这是真机项，证据不足不写 pass。
- T15 交付、T16 合并归档未做。C31-01～04 尚未全部勾选；不代签 C23/C32/C24。
