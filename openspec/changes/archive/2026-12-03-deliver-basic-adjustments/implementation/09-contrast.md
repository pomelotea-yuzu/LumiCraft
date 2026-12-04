# 09 · T09 中灰反差

日期：2026-12-03。状态：**T09 完成**。反差作为光调之后、局部渐变之前的独立计划步骤实现，按设计 §3 的中灰锚点公式对齐 T01 冻结参考表，并补灰点两侧反向响应、灰点不动、亮度＋反差组合次序与各自复位用例。

## 1. 实现

| 位置 | 内容 |
| --- | --- |
| `plan.rs` | `ContrastAdjustment { contrast }` 与 `PlanStep::ContrastAdjustment`（阶段 `working.contrast`）；`exponent_at(y) = 0.30p·clamp(log2(max(Y,1e−6)/.18),−2,+2)/2`，`y` 取本步骤入口（光调之后）的线性亮度；零值不插步骤。`steps()` 顺序：`光调 → 反差 → 局部渐变 → 裁剪`。 |
| `exec.rs` | `PointOps` 扩为 `白平衡 → 五光调 → 中灰反差`，在非预乘 RGB 上逐源像素施加；1:1 与 Fit 共用；alpha 不变，无点算子时保持零拷贝快路。 |

反差只消费 `tone.contrast`，不读光调参数；光调与反差各自在所属步骤入口取 `Y`，因此亮度改变会先改变反差步骤的锚点距离，组合结果由计划次序唯一确定。

## 2. 验证

`crates/lumicraft-core/tests/c05_reference.rs`（`cargo test -p lumicraft-core --test c05_reference`，5/5 通过）：

- **参考表 8 条**（`contrast_matches_the_frozen_reference_table`）：`contrast.plus/minus` 的 `.09/.36/.18` 六条按 `delta_y`、`combo.brightness0.5.contrast0.4.gray009` 与 `reset_reference.contrast0.4.gray009` 按 `mean_rgb`，全部落在 `3e−6 × max(1,|期望|)` 内。组合期望由独立双精度参考按 `光调 → 反差` 生成，命中即证明次序。
- **灰点两侧与锚点**（`contrast_pivots_midgray_and_runs_after_light_with_independent_resets`）：`.09` 上 ±.5 反向且 `|ΔY| ≥ .002`，`.36` 反向；`.18` 上 ±.5 的 `|ΔY| ≤ 3e−6`（灰点不动）。
- **计划次序**：`stages()` 为 `io.normalize → working.light → working.contrast`；只有反差时仅插 `working.contrast`。
- **各自复位**：组合里把亮度归零，输出逐字节等于「只保留反差」；把反差归零，输出逐字节等于「只保留亮度」；组合与两个单项输出均不同。
- 门禁：`./scripts/check.sh` 全绿（`artifacts/c05-verification/t09-gate.log`）。

## 3. 边界

- 浓淡（T10）、质感（T13）尚未接入；生产面板不启用这些控件（T16/T22）。
- 本任务只证明线性工作值与冻结参考表一致；真实 RAW/普通图差分与观感在 T27，服务层共享目标执行在 T11 打通。
