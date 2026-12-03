# 07 · T07 普通图白平衡与同源显影输入

日期：2026-12-03。状态：**T07 完成**。普通图在**一次 EV 之后**新增校色步骤；RAW 三轴仍只进一次显影；服务的工作图请求从计划的上游带值输入取值，不再各从参数表推导。

## 1. 改动

| 位置 | 内容 |
| --- | --- |
| `lumicraft-core::plan` | 新步骤 `OrdinaryWhiteBalance { temperature_offset, tint_offset }`，阶段名 `working.white_balance`；顺序为 `NormalizeInput → WorkingLinearGain(EV) → OrdinaryWhiteBalance → LocalGradient → Crop`。`ordinary_white_balance_gains(t,m)` 按设计 §3 给出三通道增益；RAW 不出现该步骤。 |
| `lumicraft-core::exec` | `execute_plan` 把校色增益传进取片／缩放：1:1 与 Fit 都在**非预乘 RGB** 上乘增益后再乘 alpha 累加；alpha 不变；无校色时保持原有零拷贝快路（字节级不变）。 |
| `lumicraft-service::working_for` | 参数改为接收已编译的 `RenderPlan`；EV 与 RAW 两轴都取 `plan.develop_inputs()`。普通图轴恒为零，RAW 三轴进同一次显影。 |
| `lumicraft-io` | `working_with_axes` 对普通图非零 RAW 轴仍按 C03-V08 拒绝；新增用例钉住零轴等价与拒绝分类。 |

显影缓存键仍只含上游项（T05）：改白平衡不会重跑解码／RAW 显影，校色在每次目标执行时施加。

## 2. 测试

- 计划：`ordinary_white_balance_follows_ev_and_raw_keeps_axes_in_develop`——普通图步骤顺序与增益、零偏移不插步骤、RAW 仍是单一 `DevelopRaw`。
- 执行器：`ordinary_white_balance_applies_after_ev_and_keeps_alpha`——逐通道精确增益、alpha 不变、复位后与仅 EV 工作图逐样一致。
- 服务：`ordinary_white_balance_directions_and_resets_are_independent`（`composition_pixels`）——色温提红压蓝不动绿，色调压绿并提红蓝；色温复位回到仅色调参考**逐字节相同**，两轴复位回到仅 EV 参考。
- io：`ordinary_source_rejects_nonzero_raw_axes_but_accepts_zero`——直接调用显影接口仍拒绝普通图非零轴；零轴与不带轴结果一致。
- 门禁：`./scripts/check.sh` 全绿（`artifacts/c05-verification/t07-gate.log`）。

## 3. 边界

- 本任务只接白平衡；亮度/高光/阴影/白色/黑色/对比度/浓淡/质感仍是 T08–T13。生产面板不启用这些控件（T16/T22 再开）。
- RAW 的独立显影对照、`developed_pixels_are_not_the_embedded_preview`、EV 只调一次等既有用例全部保留并通过；显影失败仍显式报错，不回退嵌入图。
- 校色在目标执行阶段完成，尚未做 T12 的源块/行带优化；大图性能与预算在 T12–T14 取证。
