# 08 · T08 五个光调

日期：2026-12-03。状态：**T08 完成**。五项共用入口 `Y` 的光调作为一个计划步骤实现，逐项对齐 T01 冻结参考表，并补满幅、回中、组合与「亮度≠EV」用例。

## 1. 实现

| 位置 | 内容 |
| --- | --- |
| `plan.rs` | `LightAdjustments { brightness, highlights, shadows, whites, blacks }` 与 `PlanStep::LightAdjustments`（阶段 `working.light`）；`exponent_at(y)` 按设计 §3 的五个权重与档位求和；五项全零时不插步骤。步骤顺序：普通图 `规范化 → EV → 白平衡 → 光调`，RAW `显影 → 光调`。 |
| `exec.rs` | 点算子收敛为 `PointOps`（白平衡 → 光调），在**非预乘** RGB 上逐源像素施加；1:1 与 Fit 共用，Fit 先点算子再乘 alpha 累加。alpha 不变；无点算子时保持零拷贝快路。 |

同一批的五项在同一遍求和，写值顺序不影响结果；`LightAdjustments::exponent_at` 只用步骤入口 `Y`，不做中途钳制（扩展值保留到输出量化）。

## 2. 验证

`crates/lumicraft-core/tests/c05_reference.rs` 读取 `fixtures/expected/c05_reference_table.json`，直接构造快照并执行计划：

- **逐项 ±.5**：13 条光调用例的 `mean_rgb`/`delta_y` 全部落在 `3e−6 × max(1,|期望|)` 内；高光/阴影/白色/黑色的对侧守卫 `ΔY=0`。
- **满幅 ±1**：五项在目标窗单调增强、负向反号，目标响应大于 ±.5；守卫窗仍为 0。
- **回中与组合**：五项全零逐字节等于输入；五项组合后把亮度置零，输出与「只保留其余四项」逐字节相同。
- **亮度≠EV**：亮度 +1 在 `.95` 的权重为零（像素不变），EV +1 在上游对同一输入等比放大。
- 门禁：`./scripts/check.sh` 全绿（`artifacts/c05-verification/t08-gate.log`）。

## 3. 边界

- 反差（T09）、浓淡（T10）、质感（T13）尚未接入；生产面板不启用这些控件（T16/T22）。
- 本任务只证明线性工作值与参考表一致；真实 RAW/普通图差分与观感在 T27。
- 点算子逐源像素在目标执行时计算，尚未做 T12 的源块/行带优化与预算取证。
