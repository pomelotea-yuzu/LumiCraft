# 3.3 · 最小 `ParamSpec`：三个冻结 key 与"越界即失败"

日期：2026-12-02。状态：**已实施，单测覆盖五类拒绝**；不是 V08／V09 的验收结论（填表在 7.1／7.2）。
口径来自 [06 §3](./06-selection.md)，落点在 [param.rs](../../../../../crates/lumicraft-core/src/param.rs)
与 [error.rs](../../../../../crates/lumicraft-io/src/error.rs)。

## 1. 冻结的规格表

| key | 类型 | 单位 | 范围（闭区间） | 默认 | 适用源 |
| --- | --- | --- | --- | --- | --- |
| `exposure.ev` | `F32` | `ParamUnit::ExposureValue`（`"ev"`） | `[-5, +5]` | `0` | 普通图 + RAW |
| `color.temperature` | `F32` | `ParamUnit::NormalizedOffset`（`"normalized"`） | `[-1, +1]` | `0` | **仅 RAW** |
| `color.tint` | `F32` | `ParamUnit::NormalizedOffset`（`"normalized"`） | `[-1, +1]` | `0` | **仅 RAW** |

- 表就是 `c03_specs()`，key 名单另以 `C03_KEYS` 常量固化，`keys_are_frozen_and_unique` 断言
  内容与顺序都不许漂移（D3：发布后不改名，语义变化走 `engine_version` 迁移）。
- 表里**只有这三项**。`spec_for_str("skin.smooth")` 必须是 `None`——后续切片的参数不能提前
  进校验表让 UI"顺手"接上一个还没有语义的滑杆。
- 单位是规格字段而不是注释：把滑杆值域和内部量纲混为一谈正是被逆向阶段反复踩到的坑。

## 2. 校验次序（次序本身是设计）

```
类型 → 有限性 → 源适用性 → 区间
```

- **类型不符**（塞进 `I32`／`Bool`／`Enum`／`Color`／`Text`）→ `TypeMismatch`，不做隐式转换。
- **NaN／±inf** → `NotFinite`。必须在区间判定之前：`NaN < min` 与 `NaN > max` 同时为假，
  先判区间会让 NaN 蒙混过关。
- **源适用性**在区间之前：普通图提交 `color.tint = 4.0` 报的是"该源不支持此参数"，
  而不是"越界"——用户真正的问题是这条轴对这个源不存在。
- **默认值放行**：普通图上 `color.tint = 0` 合法。UI 常整面板提交，把没动的 0 值判成错误
  会让每次改动都失败。
- **区间**：端点合法，区间外一律 `OutOfRange`。

## 3. 越界不再钳制

`ParamSpec::clamp` 已**删除**（不是加开关，也不是留 deprecated 壳）：全仓库只有它自己的单测在用，
没有生产调用者。语义换成 `ParamSpec::validate` 返回 `Result`。

理由：把 `9.0` 悄悄变成 `5.0` 会让"用户请求了什么"从审计里消失，存档里留下一个用户从没请求过的
值，也让 V09 的复位判据无从对账。

## 4. 校验不能被绕过

- `ParamSet` 的**唯一写入入口**是 `insert(key, value, source)`；无参 `set` 已移除，
  `values` 字段私有。桌面／MCP／CLI 之后都只能经这里进（5.1 的服务入口不得自带一份）。
- `insert` 失败时集合保持不变，不留半个键（`insert_is_the_only_writer_and_leaves_set_untouched_on_failure`）。
- 读取侧 `f32(key)` 不再接受调用方自带的 `fallback`——缺值时回落到**规格默认**，
  免得两条调用路径各写一个默认值。
- `ExposureEffect` 顺手改用冻结 key（原来是自造的 `exposure.exposure`）。3.5 会把普通图增益
  与 RAW 显影参数分开编译，届时这条 op 的归属再定。

## 5. 对外错误码

核心层五类原因收敛到选型 §7 已批的四个 `param` 码（`io::error::param_error`）：

| 内部原因 | 对外稳定码 |
| --- | --- |
| `UnknownKey` | `io.param.unknown_key` |
| `TypeMismatch` / `NotFinite` | `io.param.invalid_value` |
| `OutOfRange` | `io.param.out_of_range` |
| `UnsupportedForSource` | `io.param.unsupported_for_source` |

细分留在 core 供诊断，对外不扩张契约。`ParamError` 的 `Display` 只输出分类，不带 key 原文
和数值（`display_carries_no_user_data`）。

## 6. 测试

`crates/lumicraft-core/src/param.rs`（9 项）：key 冻结与唯一、单位／范围／默认／适用性、
NaN 与 ±inf、越界（含端点合法）、五种错误类型、普通图拒 RAW 专用值但放行默认值、
`insert` 是唯一写入者且失败不留痕、缺值回落规格默认、`Display` 不带用户数据。

`crates/lumicraft-io/src/error.rs`（1 项）：四个对外码齐备且不多不少，映射后阶段恒为 `param`。

## 7. 还没做

| 缺口 | 归属 |
| --- | --- |
| 三值到 `CIRAWFilter` 的映射表（符号、比例、可用区间）与 `RAW_MAPPING_VERSION` 实值 | 3.4 |
| 计划编译按源区分普通图增益与 RAW 显影参数（RAW 不再叠加同一曝光 op） | 3.5 |
| 服务入口把校验位钉在 Tauri 命令之前 | 5.1 |
| V08／V09 的正式结论 | 7.1／7.2 |
