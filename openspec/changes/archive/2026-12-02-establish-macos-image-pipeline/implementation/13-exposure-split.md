# 3.5 · 曝光按源分流：一次生效、可审计

日期：2026-12-02。状态：**已实施**；V08／V09 的正式结论仍由 7.1／7.2 填。
落点：[`exposure.rs`](../../../../../crates/lumicraft-core/src/exposure.rs)（编译）+
[`decode.rs`](../../../../../crates/lumicraft-io/src/decode.rs) 的 `exposure_plan`／`working_with_exposure`（执行）。

## 1. 规则

同一份快照里，**用户曝光只能生效一次**，且落点由源类型决定：

| 源 | 落点 | 阶段名 | 工作图上 |
| --- | --- | --- | --- |
| 普通图（JPEG／PNG） | `WorkingImage::apply_linear_gain(2^EV)` 一次 | `working.linear_gain` | 改像素 |
| RAW | `filter.exposure`（显影参数） | `raw_develop.exposure` | **一次都不改** |
| EV=0 | 不做任何事 | — | 不改 |

`ExposurePlan::compile` 是唯一的分流点。RAW 分支**不产生**增益步骤，所以"叠加同一曝光 op"
在类型上就拼不出来；要把两段计划接起来，得显式走 `ExposurePlan::audit_chain`。

> 本模块只编译曝光这一件事。完整的 `RenderPlan` 由 4.1 定义并把它并进去；之所以现在就分开，
> 是因为"RAW 不再叠同一增益 op"属于**输入契约**，等接完桌面再补就只能靠肉眼发现重复变亮。

## 2. 审计怎么抓漏调与双调

| 情形 | 抓法 |
| --- | --- |
| 漏调 | `plan.audit(requested_ev)`：请求了非零有限 EV 却没有任何曝光步骤 → `ExposureAudit::Missing` |
| 双调 | `ExposurePlan::audit_chain(&steps)`：两段都碰曝光 → `Double { first, second }` |
| 源错配 | `working_with_exposure` 先比 `plan.source != source.source_kind()` → 拒绝执行 |
| RAW 带增益 | RAW 分支额外断言 `plan.working_gain_ev().is_none()` |
| NaN | `exposure_plan` 在编译前拒（`param/invalid_value`）；`compile` 自己也把非有限折成"不做" |

审计失败对外统一落 `io.param.invalid_value`，`note` 带静态中文说明，不带用户数值。

## 3. 判据（灰块倍率 + 阶段追踪 + 参考像素）

### 3.1 普通图（可移植单测，CI 也跑）

2×2 sRGB 码值 64 灰块经 `inspect → normalize → working_with_exposure`：

- 每像素比值精确等于 `2^EV`（+1EV ×2、−1EV ×0.5、+2EV ×4，容差 1e−6）；
- alpha 逐位保持 1.0（增益只动 RGB 前三通道）；
- `plan.stages()` 恒为 `["working.linear_gain"]`，且 `develop_exposure()` 为 `None`；
- EV=0 时输出缓冲与 `normalize` 结果逐样本相同；NaN／±inf 报 `param/invalid_value`；
- 拿普通图计划喂 RAW 源（或反向）→ `io.param.invalid_value (计划的源类型与当前源不符)`。
- 扩展值不被中途夹掉：0.8 灰块 +2EV 后 `rgb_range().1 > 1.0`（V06 的前置）。

### 3.2 RAW（本机真样片，`#[ignore]`）

`raw_exposure_goes_to_the_developer_exactly_once`，R-A：

| EV | 相对 0EV 的 R 均值倍率 |
| --- | --- |
| −1 | 0.4036 |
| +1 | **2.2171** |
| +2 | 4.0626 |

- 阶段恒为 `["raw_develop.exposure"]`，`working_gain_ev()` 为 `None`；
- EV=0 的计划结果与零调整显影**逐样本一致**；
- 倍率被夹在 `(1.2, 3.0)`：显影曲线在 +1EV 实测约 ×2.2，**若又被叠一次 `2^EV` 就会跳到 ≈4.9**，
  越过上限——这就是"用倍率而非肉眼检出双调"。

## 4. 一条不等价，必须写清楚

`filter.exposure` **不是**纯线性增益。同一张 R-A 上：

| 路径 | 0 → +1EV 的 R 均值倍率 |
| --- | --- |
| 普通图 `apply_linear_gain` | 精确 ×2.000 |
| RAW 显影 `filter.exposure` | ×2.217（0→−1EV 为 ×0.404 而非 ×0.5） |

原因：显影旋钮走的是解码器自身的色调曲线（还叠加 `baselineExposure≈0.3` 的偏置），
而普通图增益是对工作像素的纯乘法。**同一个 EV 数字在两类源上观感不等价**——这是已定口径
（选型 §4「基础解码器偏置不算第二个用户增益」）的直接后果，不是缺陷，但：

- 文档、验收与用户说明里不得把两者当成同一件事；
- 跨源对比（同一编辑值在 NEF 与 JPG 上）不能按"倍率相同"设预期；
- 3.4 §4 的两轴响应表与本页的倍率都属 `RAW_MAPPING_VERSION = "1"`，改曲线要 bump。

## 5. 还没做

| 缺口 | 归属 |
| --- | --- |
| `ImagingSnapshot` / `RenderPlan` 的完整身份（同序计划、目标尺寸不进编辑状态） | 4.1 |
| 两轴偏移经计划下发（目前只有 EV 走计划，两轴仍需显式 `RawSettings`） | 4.1／4.2 |
| 服务入口用同一份计划供预览与导出 | 5.1、5.3 |
| V08／V09 正式结论 | 7.1／7.2 |
