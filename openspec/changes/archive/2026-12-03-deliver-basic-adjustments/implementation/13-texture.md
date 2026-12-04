# 13 · T13 三个质感步骤

日期：2026-12-03。状态：**T13 完成**。去雾、清晰度、纹理按设计次序接入计划与执行：1:1 与 Fit 都走源块处理，源码边缘截窗、alpha 不变、`A=0` 恒零。

## 1. 实现

| 位置 | 内容 |
| --- | --- |
| `plan.rs` | 新步骤 `PlanStep::Dehaze/Clarity/Texture`（阶段 `working.dehaze/clarity/texture`），次序在饱和度之后、局部渐变之前；零值不插步骤。`RenderPlan::neighborhood_ops()` 汇总三项带值配置，`neighborhood_radii()` 由其半径表派生。 |
| `neighborhood.rs` | `NeighborhoodOps` 与 `process_core`：源块内先逐源像素施加点算子，再按设计顺序跑活跃质感阶段；两缓冲复用、逐阶段收缩有效区（`stage_input_region`）；公式按设计 §3（去雾 `V=B_32(min)` 与黑白保护；清晰度 `B_2−B_12`；纹理 `Y−B_2`）。 |
| `exec.rs` | `execute_plan` 取 `neighborhood_ops()` 传给执行：Full/Region 走 `take_window_detail`（逐源块处理后按源坐标施加局部增益），Fit 走 `scale_window_detail`（逐目标行带累加源块处理后的预乘样本，源块按固定源顺序遍历）；无质感时保持原零拷贝／行带路径与逐位输出。 |

## 2. 验证

引擎级（`neighborhood.rs`，11/11）：

- **B07 固定余弦窗**：4 px 纹理 ±.5 反向且响应 ≥32 px 的 2 倍；32 px 清晰度 ±.5 反向且 ≥4 px 的 2 倍；平坦窗 `|ΔY| ≤ 1e−6`。
- **雾幕**：灰雾 .55 的 +.5 压暗 ≥.02、−.5 提亮 ≥.02；`.01` 黑保护窗 `|ΔY| ≤ 1e−6`。
- **alpha 与边缘**：300×40 图案跨 256 块界，纹理输出与独立双精度直接截窗求和逐通道在 `3e−6 × max(1,|期望|)` 内一致；alpha `0 / 1⁄65535 / 0.5 / 1` 原样，全透明像素 RGB 保持 0。
- **默认与撤去**：零配置与源逐字节相同、半径表为空、scratch 为 0；三项两两输出不同，组合撤去任一轴都与组合不同。
- 源块 scratch 峰值 2,461,056 B（全开）。

接线级（`exec.rs`，26/26）：

- **计划步骤**：中性只插 `io.normalize`；三项同时非零时阶段序列为 `dehaze → clarity → texture`。
- **1:1 与块界**：300×40 纹理计划在全尺寸有 >1000 像素改变；`Region(240,8,60×24)` 跨 256 块界与全尺寸同坐标逐位相同。
- **Fit 独立参考**：64×48→32×24、纹理 `+.5`，与独立双精度「直接截窗半径 2 → 2×2 面积平均」参考逐通道在 `3e−6` 内一致；中性 Fit 与带值 Fit 不同。

门禁：`./scripts/check.sh` 全绿（`artifacts/c05-verification/t13-gate.log`；引擎首轮日志 `t13-engine-gate.log`）。

## 3. 边界

- 真图观感与三个质感的量化比例取证在 T28；服务层真 RAW／普通图差分在 T27。
- 生产面板仍不启用质感控件（T16/T22 在全部像素效果就绪后才启用）。
- Full 的流式行带交付与预算租约在 T14；本轮 Full 输出缓冲区即最终成片，scratch 仍按源块上限。
