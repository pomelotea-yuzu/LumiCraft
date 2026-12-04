# 05 · T05 三层成像身份

日期：2026-12-03。状态：**T05 完成**。`develop_key` / `imaging_id` / `plan_id` 按设计 §4 的字段表拆开；普通图颜色偏移与下游十一项不再作废显影缓存，编码策略只进后两层。

## 1. 改动

| 位置 | 内容 |
| --- | --- |
| `ImagingSnapshot::canonical_develop` | 源身份/类型、engine、解释版本、RAW 的 `raw_mapping`、上游带值参数（普通图仅 EV；RAW 为 EV/色温/色调）；不含 codec、裁剪、局部、目标与修订 |
| `ImagingSnapshot::canonical` | 源与版本组（`raw_mapping` 仅 RAW）、codec、**全部非默认参数**、裁剪、局部 |
| `RenderPlan::compile` | `plan_id = digest(canonical + target)`，成像身份跨目标恒定 |
| `DevelopInputs` | 新增 `develop_inputs()`：一次性给出 EV / 色温 / 色调，普通图颜色偏移与下游项恒不进入；`steps()` 改用该结构 |
| 版本组合 | `validate_params` 拒绝「普通图持 `raw_mapping`」与「RAW 缺映射版本」 |

默认值在计划入口即归一：显式 `±0` 与缺席不产生身份差异，不依赖账本先 `normalized`。参数仍按 key 有序，写入顺序不影响身份；修订号不进任何一层。

## 2. 字段表测试

`three_identity_layers_follow_the_field_table` 直接构造快照（不经账本）逐项核对：

- 普通图 EV 变 → 三层全变；普通图色温/色调/亮度/对比度/自然饱和度/纹理/去雾变 → 显影键不变，成像与计划变。
- 裁剪＋局部 → 显影键不变、成像变；目标只换计划身份。
- RAW 三轴各自变 → 显影键、成像、计划均变；`raw_mapping` 变化只对 RAW 生效。
- 普通图持 `raw_mapping`、RAW 缺映射 → `plan.invalid_version_combination`。
- 修订号变化三层不变；`-0.0` 与缺席三层一致；两种参数写入顺序 `canonical` 逐字相同。
- 编码策略变化：显影键不变、成像变（`develop_key_ignores_crop_and_gradient_but_not_global_params`）。
- `develop_inputs_share_the_upstream_field_table`：普通图颜色偏移不进显影输入，RAW 三轴就位，±0 归一为零。

## 3. 边界与后续

- 服务 `working_for` 目前仍从快照参数表提取 EV/白平衡；T07/T11 改接 `DevelopInputs`，本任务不声称 I/O 已共用。
- 存档版本组的完整校验与 `engine 0.2.0` 迁移在 T06；这里只拒绝与源类型不自洽的 `raw_mapping` 组合。
- 实际显影调用次数、缓存命中与驱逐由 T26 以真实执行取证，不用本任务的身份串代签。

## 4. 验证

- core 86 项、服务/io/壳层与 Node 用例：`./scripts/check.sh` 全绿（`artifacts/c05-verification/t05-gate.log`）。
- io 的旧「普通图 `raw_mapping` 换身份」断言改为：普通图身份忽略该字段且编译拒绝非法组合。
