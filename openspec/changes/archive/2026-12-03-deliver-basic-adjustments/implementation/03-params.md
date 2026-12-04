# 03 · T03 集中注册十四项

日期：2026-12-03。状态：**T03 完成**。只改参数规格、文档准入与相关断言，不实现像素；普通图颜色偏移在此层合法，RAW 底层轴接口与旧档负例保持原样。

## 1. 改动

| 文件 | 内容 |
| --- | --- |
| `crates/lumicraft-core/src/param.rs` | 新增 `Domain::{Tone, Detail}`；`ParamSpec` 增加 `step`（控件偏好，不参与校验/量化）；`C05_KEYS` 十四项与 `specs()`；`c03_specs()` 保留三项历史子集；`spec_for*` 改用十四项表 |
| `crates/lumicraft-core/src/document.rs` | `GLOBAL_PARAM_KEYS` 指向 `C05_KEYS`；局部白名单仍只有 `exposure.ev`；越界/非有限不再冒充「未知 key」，按 `DocumentError::Parameter` 返回 |
| `crates/lumicraft-core/src/plan.rs` | 未知 key 仍拒绝；普通图 + 色温/色调快照可编译（像素步骤留 T07） |
| `crates/lumicraft-core/src/lib.rs` | 导出 `C05_KEYS`、`specs` |

十四项元数据（全部 `F32`／默认 `0`／`AllSources`）：

| key | 单位 | 范围 | 步长 |
| --- | --- | --- | --- |
| `exposure.ev` | EV | ±5 | 0.05 |
| `color.temperature` / `color.tint` | 偏移 | ±1 | 0.01 |
| `tone.brightness` / `highlights` / `shadows` / `whites` / `blacks` / `contrast` | 偏移 | ±1 | 0.01 |
| `color.vibrance` / `color.saturation` | 偏移 | ±1 | 0.01 |
| `detail.texture` / `clarity` / `dehaze` | 偏移 | ±1 | 0.01 |

## 2. 版本与作用域分层

- 规格层：十四项对普通图与 RAW **同表准入**；`ParamSpec::validate` 不再按源拒绝颜色偏移，只校验类型、有限性与闭区间。
- 文档层：`EditDocument::validate(extent, source)` 对两类源都接受十四项；越界、NaN/∞、错类型分别报 `ParamError`。
- 仍有效的负例（不在本任务重释）：普通图把非零 RAW 轴直接送 `working_with_axes` 由 io 拒绝（C03-V08，测试未动）；C04 旧标签上的普通图非零 WB 由 T06 的版本校验拒绝。
- `step` 只用于将来 UI 生成，存档与合法连续值不量化；校验不做 `clamp`。

## 3. 测试

- 新增/改写：`keys_are_frozen_and_unique`、`unit_range_default_step_and_applicability_are_recorded`、`fourteen_keys_are_admitted_for_both_sources`、`ordinary_admits_color_offsets_but_raw_axis_entry_stays_separate`、`global_validation_uses_c05_admission_and_keeps_old_negatives_elsewhere`、`unknown_parameters_are_refused_and_c05_color_offsets_are_admitted`。
- 覆盖：14 行默认/正负端点回中；未知 key、错类型、NaN/∞、越界；普通图与 RAW 双向准入；局部作用域仍仅 `exposure.ev`；文档越界报 `param.out_of_range` 而非未知 key。
- 门禁：`./scripts/check.sh` 全绿（`artifacts/c05-verification/t03-gate.log`），core 84 项、服务/壳层与 17 条 Node 用例均通过。

## 4. 留给后续

- 普通图颜色步骤、光调/反差/浓淡/质感的像素实现与顺序由 T07–T13 落地；本任务不产生任何像素效果。
- `engine_version` 升到 `0.2.0` 与版本组准入、旧档迁移一起在 T06 处理；现在仍写 C04 的 `0.1.0` 标签。
- 三层成像身份按字段拆分（T05）与生产控件（T16）尚未开始。
