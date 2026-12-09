# C31 · 实施摘要 20 · C31-01～04 判据对照与 T10 边界（T15，2026-12-09）

## C31-01 · 下游更改不击穿上游，真正变化的输入不沿用旧块

| 判据 | 证据 | 状态 |
| --- | --- | --- |
| 改一笔只失效相交块，不击穿全缓存 | `implementation/04` `only_intersecting_block_signature_changes_on_brush_edit` | pass |
| 拖 LUT 强度/换分析绑定全局失效，保留绑定 | `implementation/05` `lut_strength_changes_block_key_global_part`；`implementation/14` 分析换绑反例 | pass |
| 配方隔离反例（A 预热→B 不命中） | `changed_recipe_does_not_hit_stale_tiles` | pass |
| 冻结票暖块命中不绕过原片重验 | `implementation/18` `frozen_execution_reverifies_source_even_with_warm_tiles` | pass |
| 同长度换源被拒、不发布、票身份不变 | `implementation/15` `reopen_verified_rejects_same_size_replacement`；`implementation/18` | pass |
| 真 RAW 显影键/分析键、真机 GUI 手势轨迹 | `matrix_e2e.rs::v16_raw_axis_changes_cache_key`（合成层）；`c13_lut_usage_trace.rs`（`#[ignore]` 真机） | 合成层 pass；真机轨迹待真机 |

## C31-02 · 同目标、同构建的整图参考对照

| 判据 | 证据 | 状态 |
| --- | --- | --- |
| 直角/点算子/局部/细转逐块拼接与整图逐位相等 | `c31_tile_stitch`（max_diff=0） | pass |
| Full/Region 块执行与整图一致、暖态命中 | `tiled_full_matches_whole_and_warm_hits`、`tiled_region_matches_whole_window` | pass |
| 非零 Region 独立足迹上界、未知依赖扩大到全域 | `implementation/01` `input_footprint_for`；`implementation/17` T01 几何基线 | pass |
| Fit 回退整图（不拼块） | `fit_target_falls_back_to_none` | pass |
| 正式成片独立读回 | `tests.rs` `image::open` 读回验 alpha/亮度；`export_acceptance.rs` | pass |

## C31-03 · 大图足迹中间量减少，受限预算下仍按原语义执行

| 判据 | 证据 | 状态 |
| --- | --- | --- |
| 锁定旧路径实际读/写/分配基准 | `implementation/17` T01 基线（几何解析口径） | pass |
| 可避免中间写入与峰值低于旧路径 | T01：写入 -97.58%、峰值 -98.75%，探针断言严格小于 | pass |
| 预算紧时驱逐后逐级缩块，不改像素 | `implementation/11` `tile_size_shrinks_then_falls_back` | pass |
| 缩块拼接逐位相等、租约不双重计费 | `shrunk_tiles_stitch_equal_and_lease_not_double_counted` | pass |
| 邻域暂存跨块复用、同窗口源块不随 tap 次数重复求值 | `implementation/02` 源块取样共用；`SourceStages` 一次决策表 | pass（合成层） |
| 运行时读写字节与峰值（正式入口） | T01 为几何口径，未做运行时分配器采样 | 待 T10 正式入口/真机 |

## C31-04 · 驱逐、取消、失败与持有交错

| 判据 | 证据 | 状态 |
| --- | --- | --- |
| 工作图解码前持租并移交 | `implementation/12` `working_for` + `insert_with_lease` | pass |
| 执行重开/同票重试同句柄限读、分配前计费 | `implementation/15` `reopen_verified` + 3 项反例 | pass |
| 帧租约活到前端 ack，迟到/未应答不早退 | `implementation/13` `frame_ack.test.js` + `frame_accounting.rs` | service/JS pass；进程级隔离待真机 |
| 驱逐仍持有、末持有者退租一次 | `block_cache.rs` 驱逐屏障；`eviction_reclaims_residency_but_holder_keeps_lease` | pass |
| 取消/失败账本回收、无半成品/临时文件 | `exit_export_injection.rs`（494–539）；`implementation/11` | pass |
| C32 工作集/计费/回收接口 | `implementation/16` `execution_budget()` | pass |

## T10 边界与决策

- **现状**：`render` 已接 `render_tiled`，覆盖预览与出片共用的计划入口；冻结 `execute_frozen` 的 Original 走分带 `execute_full_band_with_stages`、Fit2048 走整图 `execute_plan_with_stages`，二者与块执行共享核心算子，但未走块缓存复用。
- **为何不直接接 `render_tiled`**：
  - Original 分带是流式低内存写出，`render_tiled` 会物化整张 `WorkingImage`，反而抬高峰值（与 C31-03 目标相反）；
  - Fit 是 O→Fit 面积平均采样，`render_tiled` 对 Fit 明确返回 `None`（`fit_target_falls_back_to_none`），简单拼块会改变像素语义，触碰 D2 红线。
- **决策**：保留分带/整图写出，不为其套块缓存复用；块复用收益集中在交互预览（同一 LUT/蒙版反复调），冻结出片是一次性执行、暖块命中有限。T10 已完成可安全交付的部分：冻结票换源反例（R06）、同句柄重验、C32 诊断。若后续确需出片块复用，须作为独立 Change 重新设计 Fit 块采样语义并附像素等价证据，不在本 Change 临时改写。
- 该决策不改首版必做功能范围：C31-01～04 的像素/身份/预算判据均已覆盖，块复用作为执行方式而非成像能力。

## 交付边界

- 真机未测：真 RAW 轨迹（`c13_lut_usage_trace.rs` 两条 `#[ignore]`）、帧进程级隔离/恢复、GUI 手势（T14 原文要求的确认蒙版/LUT/强度/修边）。
- T16 归档前须先整理主规范层级（移除 C30 遗留 `## ADDED Requirements`、分组标题改说明文字），严格校验后再合 C31 增量。
- 不代签 C23/C32/C24；不 push。
