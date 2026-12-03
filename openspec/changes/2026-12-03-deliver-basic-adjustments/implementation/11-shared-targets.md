# 11 · T11 共享目标执行

日期：2026-12-03。状态：**T11 完成（两轮）**。预览、导出与各取值目标共用同一份带值 `RenderPlan`；普通图与真 RAW 的 100% 取片、全尺寸帧与确认导出逐字节一致。

## 1. 接线审计（上下游唯一来源）

| 位置 | 结论 |
| --- | --- |
| `lumicraft-service/src/lib.rs` `render`（约 1001–1022 行） | 先 `RenderPlan::compile(snapshot, target)`，再用同一计划 `working_for` 与 `execute_plan`；不接受调用方另传的 EV／轴值。 |
| `working_for`（约 1024–1068 行） | 缓存键用 `plan` 的 `develop_key`，下游显影参数取 `plan.develop_inputs()` 一次性交给 `exposure_plan`／`working_with_axes`；不从 UI 或当前可变状态取第二份。 |
| `request_preview_observed`（约 740–771 行） | 请求时冻结候选文档快照并编译计划，票据带 `plan_id` 与快照；执行期只认票据。 |
| `submit_export`／`export_inner`（约 835–932 行） | 接纳点冻结确认快照并编译 `Full` 计划；执行前重验源，再按该快照渲染并核对 `plan_id`。 |
| `PointOps`（`lumicraft-core/src/exec.rs`） | 白平衡 → 五光调 → 中灰反差 → 自然饱和度 → 饱和度，全部消费计划内步骤；裁剪与局部由 `execute_plan` 的同一配方执行。 |

未发现 UI、快照或缓存各自推导上游值的旁路；本次任务无代码改动，只补取证。

## 2. 第一轮：最小检查点（供 T20）

新增 `crates/lumicraft-service/tests/shared_targets.rs`：

- **普通图**（`ordinary_ev_and_temperature_match_region_full_and_export`）：合成 64×48 不透明渐变，EV `+0.5`、色温 `+0.3`；`Region(17,11,24×16)`、`Full` 与确认导出的 RGBA8 逐通道相同；全尺寸帧与成片逐字节相同。实测检查点：`revision=1 plan=5a47b2ef69734c11 stages=["io.normalize","working.linear_gain","working.white_balance"] pixel0=[0,0,147,255]`。
- **真 RAW**（`raw_ev_and_temperature_match_region_full_and_export`，`#[ignore]`）：`datasets/raw-samples/_DSC3073.NEF`（SHA-256 `34d33177dc6e6ca74411840c352cee9ad6496699493d10f50e29957bf49972c5`），EV `+0.5`、色温 `+0.3`、色调 `−0.1`；`Region(2000,1400,640×480)`、5568×3712 全尺寸帧与确认导出 PNG 逐通道相同。实测检查点：`revision=1 plan=c68547cd3bd94677 stages=["raw.develop"] pixel0=[254,254,255,255]`，本机 26.48 s。
- 命令：`cargo test -p lumicraft-service --test shared_targets -- --nocapture`；RAW 加 `--ignored`。

## 3. 第二轮：全组与兼容

同一测试文件（合成用例 5/5，门禁内自动执行）：

- **全组点调色**（`point_group_matches_region_full_and_export_in_design_order`）：EV、色温、色调、五光调、反差、自然饱和度、饱和度共 11 项非默认；阶段序列断言为 `io.normalize → working.linear_gain → working.white_balance → working.light → working.contrast → working.vibrance → working.saturation`；取片、全尺寸帧与成片逐通道相同。
- **现有裁剪与局部**（`crop_and_local_carry_point_group_through_targets`）：EV＋色温＋反差＋自然饱和度叠加裁剪 `[9,4) 40×28` 与 `−0.8 EV` 局部渐变；全尺寸等于裁后尺寸，取片与成片全部相同。
- **DPR**（`dpr_is_diagnostic_and_does_not_change_target_pixels`）：物理目标相同的两张取片在 `dpr_milli=2000` 与 `1000` 下逐字节相同。
- **Fit 与中性兼容**（`fit_and_neutral_stay_compatible_with_the_valued_plan`）：中性参数只插 `io.normalize`，全尺寸帧与成片逐字节相同；带值 Fit 与中性 Fit 不同且尺寸正确；放大请求仍返回原尺寸（只缩不放）。
- 门禁：`./scripts/check.sh` 全绿（`artifacts/c05-verification/t11-gate.log`，含 5 条合成用例通过、RAW 用例 ignored 属预期）。

## 4. 边界

- 本任务证明共享执行与目标一致性；质感三项（T13）、Fit 的独立浮点面积参考（T29）与真 GUI 闭环（T20、T27）不在本轮。
- 生产面板尚未启用这些控件（T16/T22）；RAW 用例需要本机样片，未安排样片的机器上标 `blocked` 而非通过。
