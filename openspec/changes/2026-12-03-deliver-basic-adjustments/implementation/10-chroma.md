# 10 · T10 两种浓淡

日期：2026-12-03。状态：**T10 完成**。自然饱和度与统一饱和度作为反差之后、质感之前的两个独立计划步骤实现，按设计 §3 保留 `Y` 的色度增益对齐 T01 冻结参考表，并补 B06 的低／高色度关系、灰块守卫与组合复位用例。

## 1. 实现

| 位置 | 内容 |
| --- | --- |
| `plan.rs` | `VibranceAdjustment { vibrance }` 与 `PlanStep::VibranceAdjustment`（阶段 `working.vibrance`），增益 `1+.60p·(1−s(.18,.70,S))`，`S` 取本步骤入口；`SaturationAdjustment { saturation }` 与 `PlanStep::SaturationAdjustment`（阶段 `working.saturation`），增益 `1+.60p`。零值不插步骤。次序：`光调 → 反差 → 自然饱和度 → 饱和度 → 局部 → 裁剪`。 |
| `exec.rs` | `PointOps` 扩为 `白平衡 → 五光调 → 中灰反差 → 自然饱和度 → 统一饱和度`；两项都按 `RGB = Y + (RGB−Y)·增益` 保留步骤入口 `Y`，在非预乘 RGB 上逐源像素施加；alpha 不变。 |

自然饱和度先按入口 RGB 算 `S` 再决定增益，统一饱和度再按新的入口 `Y` 缩放；即使两者都保留 `Y`，次序仍会影响中等饱和度的自然饱和度权重，故按设计固定为自然饱和度在前。

## 2. 验证

`crates/lumicraft-core/tests/c05_reference.rs`（`cargo test -p lumicraft-core --test c05_reference`，7/7 通过）：

- **参考表 14 条**（`chroma_adjustments_match_the_frozen_reference_table`）：自然饱和度 ±.5 的 low/mid/high/gray 与统一饱和度 ±.5 的 low/high/gray 全部 `mean_rgb` 落在 `3e−6 × max(1,|期望|)` 内。
- **B06 色度关系**（`vibrance_weights_low_chroma_and_saturation_is_uniform_with_independent_resets`）：
  - 自然饱和度 +.5 时 `C出/C入` 低 > 中 > 高，低色度约 1.3；−.5 时与 1 的距离低 > 中 > 高，低色度约 0.7；高色度（`S≥.70`）±.5 输出逐字节等于输入。
  - 统一饱和度 ±.5 时低、高色度比率相同（差 ≤ `1e−6`，受 f32 输出舍入限制），且分别约 1.3／0.7。
  - 灰块 `C=0` 在两项、两方向下都不染色（逐字节等于输入）。
- **组合与次序**：`stages()` 为 `io.normalize → working.vibrance → working.saturation`；组合把自然饱和度归零，输出逐字节等于「只保留饱和度」；把饱和度归零，输出逐字节等于「只保留自然饱和度」；组合与两个单项均不同。低色度块两步连乘 `1.3 × 1.3 = 1.69` 落在 `1e−5` 内。
- 门禁：`./scripts/check.sh` 全绿（`artifacts/c05-verification/t10-gate.log`）。

## 3. 边界

- 质感（T13）、共享目标执行完整检查点（T11）尚未接入；生产面板不启用这些控件（T16/T22）。
- 本任务只证明线性工作值与冻结参考表一致；真实 RAW/普通图差分与观感在 T27。
