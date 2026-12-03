# 12 · T12 源块、halo 与 Fit 行带

日期：2026-12-03。状态：**T12 完成**。邻域执行所需的源块几何、逐阶段有效区与 `f64` 滑动窗原语落地；Fit 改为 4 MiB 行带累加，并以独立双精度线性面积参考验收。

## 1. 实现

| 位置 | 内容 |
| --- | --- |
| `neighborhood.rs`（新） | 块核心以源原点 `(0,0)` 对齐 `256×128`；`padded_region` 加 halo 后裁到源边；`stage_input_region` 按余下半径之和逐阶段收缩有效区；`HALO_MAX=46`（去雾 32＋清晰度 12＋纹理 2）。 |
| `neighborhood.rs` `box_mean_core` | alpha 加权方窗平均：`f64` 列累计维护乘 alpha 分子与分母、横纵滑动 O(1)／像素，不扫描整窗；源边按实际样本截窗；全透明零权重输出 0。 |
| `neighborhood.rs` `block_scratch_bytes` | 无活跃邻域阶段返回 0；全开为两块 `348×220` `RGBAf32`（各 1,224,960 B）＋清晰度两半径并行的 `f64` 列累计，共 2,461,056 B。 |
| `plan.rs` | `RenderPlan::neighborhood_radii()`：只含非默认质感项，固定次序去雾 → 清晰度 → 纹理；全默认时为空。 |
| `exec.rs` `scale_window`／`accumulate_band` | Fit 目标按行带累加：每目标像素 32 B 的预乘 RGB/alpha `f64` 面，带高按 4 MiB 预算 checked 计算（含列／行区间描述）；累加次序与旧逐像素实现一致，输出逐字节不变。 |

## 2. 验证

- **源块几何**（`block_cores_tile_the_source_and_halo_clips_at_edges`）：800×400 分 16 块、核心无缝无叠铺满；左上块只缺左／上 halo（302×174），内部块四侧齐全（348×220），末块贴源右下边界。
- **逐阶段收缩**（`stage_input_regions_shrink_by_each_active_radius`）：`[32,12,2]` 时三段输入分别为核心+46／+14／+2，核心始终完整。
- **块交界、源边、小/零 alpha 对独立截窗求和**（`box_mean_matches_direct_summation_across_block_boundaries_and_source_edges`）：300×140 图案跨 256 列块界，半径 3，块拼接结果与逐像素直接截窗的双精度参考在 `3e−6 × max(1,|期望|)` 内一致；alpha 覆盖 `0 / 1⁄65535 / 0.5 / 1`；全透明角零权重输出恰好 0。
- **Fit 独立线性参考**（`fit_matches_independent_linear_area_reference_with_alpha_and_gradient`）：37×23→16×10 非整数缩放＋源坐标局部渐变＋alpha 四档，逐通道落在 `3e−6 × max(1,|期望|)`，直接比较工作值。
- **峰值记录**：Fit 行带（含列／行描述）1600×1000 为 4,149,760 B、3840×2160 为 4,178,976 B，均 ≤4 MiB 且远小于整目标累加面（1600×1000 为 51.2 MB）；源块全开 2,461,056 B；无质感阶段 0 B（`block_scratch_bytes(&[]) == 0`，`neighborhood_radii()` 为空）。
- 门禁：`./scripts/check.sh` 全绿（`artifacts/c05-verification/t12-gate.log`；行带首轮日志 `t12-band-gate.log`）。

## 3. 边界

- 三个邻域效果本身（去雾／清晰度／纹理）由 T13 接入 `box_mean_core` 并消费 `stage_input_region`；本轮只交付可独立复核的几何与窗原语。
- Fit 的源块拼接在执行侧的接线随 T13 一起生效；当前 Fit 行带直接读工作图，数值判据已由独立参考覆盖。
- 生产面板不启用质感控件（T16/T22），真实图量化区别在 T28。
