# 26 · T26 工作图缓存与单次效果

日期：2026-12-04。状态：**T26 完成**。两类源（普通图 `DSC_0055.JPG`、真 RAW `_DSC3073.NEF`）逐项改显影上游、下游、局部、裁剪与执行目标，强制驱逐后继续；身份字段、缓存计数与像素证据三路独立取证，全部落在 B05 字段表上。

## 1. 取证方式

新增 `lumicraft-service` 集成测试 `work_cache_single_effect.rs`（3 条：合成夹具入门禁、真普通图与真 RAW 为 `#[ignore]` 本机执行）。每步同时断言：

1. **身份字段**（设计 §4 字段表）：`develop_key` / `imaging_id` / `plan_id` 逐层变化；
2. **缓存计数**：`cache_stats()` 的 hits/misses 增量；每次 miss 在 `working_for` 恰好触发一次 `working_with_axes`（普通图＝一次解码，RAW＝一次 CIRAWFilter 显影），并以 trace `cache miss` 事件数与统计数闭环核对；
3. **像素证据**：效果可见（前后帧不等）、下游与局部归零逐字节回原（EV 不重复施加）、驱逐重算逐字节复现——不以只比缓存字符串替代实际执行验证。

「阶段」取 `RenderPlan::stages()` 实测值；「重算像素」＝每次显影调用的工作图像素数（`effective_size` 乘积）累计，执行像素＝每次交付帧尺寸乘积，均从实测打印取得。

## 2. 普通图矩阵（`DSC_0055.JPG`，SHA-256 `f2a3ae10…dc89cd37`，3712×5568 显示尺寸，方向 6）

构建 `d1a3677`＋T26 测试；实测逐行（`artifacts/c05-verification/t26-real-samples.log`）：

| 步骤 | develop_key | imaging_id | plan_id | hits/misses | 显影次数 | 像素证据 |
| --- | --- | --- | --- | --- | --- | --- |
| S0 EV 0.4 | K1 | I1 | P1 | 0/**+1** | 1 | 首解码；工作图 20,668,416 px/次 |
| S1 对比度 0.3 | K1 | 变 | 变 | +1/0 | 1 | 效果可见；`working.contrast` 入 stages |
| S1b 对比度归 0 | K1 | 回 I1 | 回 P1 | +1/0 | 1 | **逐字节回基线**（EV 未重复施加） |
| S2 普通图色温 0.2→0 | K1 | 变→回 I1 | 变 | +2/0 | 1 | `working.white_balance`；效果可见、归零回原 |
| S3 换目标 Full／Region | K1 | 不变 | 变 | +2/0 | 1 | Region 与 Full 同工作图逐通道对齐 |
| S4 局部渐变加入→移除 | K1 | 变→回 | 变 | +2/0 | 1 | `working.local_gradient`；效果可见、移除回原 |
| S5 裁剪 1200×900 | K1 | 变 | 变 | +2/0 | 1 | Full 交付＝裁后尺寸 |
| S6 EV 0.7 | **变** | 变 | 变 | 0/**+1** | 2 | 恰一次重显影；效果可见 |
| S6b EV 回 0.4 | 回 K1 | 回 | 回 | +1/0 | 2 | 同键暖命中，逐字节复现 S5 |
| S7 强制驱逐→重算 | K1（重插） | — | — | 0/**+1** | **3** | 重算逐字节复现；再渲染暖命中 |

显影重算像素累计 3×20,668,416＝62,005,248 px；trace miss 事件数＝统计 misses。

## 3. 真 RAW 矩阵（`_DSC3073.NEF`，SHA-256 `34d33177…f49972c5`，5568×3712，方向 1）

三轴**逐项**各触发一次实际显影，下游不触发：

| 步骤 | 显影次数 | 证据 |
| --- | --- | --- |
| S0 EV +0.4 | 1（累计 20,668,416 px） | miss +1；stages `["raw.develop"]`；Fit 交付 400×267 |
| S1 色温 +0.3 | 2（累计 41,336,832 px） | develop_key 变、miss +1、fit1≠fit0 |
| S2 色调 −0.1 | 3（累计 62,005,248 px） | develop_key 变、miss +1、fit2≠fit1 |
| S3 对比度 0.3→0 | 3（不增） | 显影键不动、imaging 变；归零 fit3b＝fit2 **逐字节**（三轴各只施加一次） |
| S4 Full／Region | 3（不增） | miss +0、hit +2；Region(2000,1400,640×480) 与 Full 逐通道相同 |
| S5 强制驱逐→重算 | **4**（累计 82,673,664 px） | 重算 Region 逐字节复现；再渲染暖命中 |

RAW 显影调用次数＝miss 增量＝trace miss 事件数＝4；普通图与 RAW 的 `working_for` 无第二解码路径（失败即传播，不回退嵌入图）。

## 4. 结论与边界

- B05 字段表逐行成立：上游换三层、下游与局部暖命中换 `imaging_id`、目标只换 `plan_id`、修订号不进任何一层（由 T05 身份测试背书）。
- 驱逐与命中输出一致；新效果与 RAW 三轴各执行一次、不重复 EV（归零回原逐字节证明）。
- 合成夹具同矩阵入门禁（`single_effect_field_table_drives_cache_and_pixels`，命中 `./scripts/check.sh`，`artifacts/c05-verification/t26-gate.log` 全绿）；真样片证据为最终构建复跑留 T35。
- 本任务不动生产代码：缓存与显影路径按 T05/T07/T13 已接好的实现取证，无新改动。
