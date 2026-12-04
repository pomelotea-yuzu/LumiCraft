# 04 · 点曲线算子（T04）

日期：2026-12-04。范围：D2／C06-02 的曲线部分。不包含颜色混合（T05）、快照与计划字段（T06）、
右栏控件（T09）。曲线**不改** RAW 显影参数，也不碰 alpha。

## 做了什么

- `core/src/color.rs`：`srgb_encode`／`srgb_decode`。正常范围与 `lumicraft_io::icc` 的
  分段公式、常数完全一致（io 侧新增逐点对照测试守着）；负值按保持零点的有符号扩展
  （`f(−x) = −f(x)`），大于 1 的线性值照常编码出大于 1 的码值——**不钳平**。
- `core/src/curve.rs`：
  - `CurveLut`：每条曲线在 0…4096 整数刻度上的采样（4097 个 `f32`）。控制点都落在整数刻度，
    段间线性，因此"整数刻度采样 + 表内线性插值"与逐点求值是**同一个函数**，查表不是近似。
  - `CurveLut::eval`：0…1 查表插值；越界只延续端点偏移（`y0 + x`、`y1 + x − 1`），
    输入不被夹回 [0,1]，也不会自造过冲。
  - `CurveOps`：四条曲线的运行时算子。先编码 → RGB 总曲线 → 所属通道曲线 → 解码；
    **没有任何曲线作用的通道原样返回**（不来回编码，避免无谓舍入）。
    四条全中性（含显式单位线）时 `from_curves` 返回 `None`，执行侧走旁路。
- `exec.rs`：逐像素阶段从"点算子"扩成 `SampleStage { point, curves }`，
  顺序固定为 **C05 点算子 → 质感 → 曲线 → 局部增益**（设计 §D2）。点算子仍随源块进
  `process_core`（质感之前），曲线在质感之后，四处采样路径（1:1 取片、1:1 带质感、
  Fit 面积平均、Fit 带质感）都接上。
  新增 `execute_plan_with_curves`／`execute_full_band_with_curves`：预览、100% 与分带导出
  走同一条采样链；T06 把 `CurveOps` 收进计划后，这两个入口会被计划携带的曲线取代。

## 证据（判据 → 结果 → 命令）

| 判据 | 结果 | 命令／用例 |
| --- | --- | --- |
| 传递函数：锚点、分段拐点、负值符号对称、扩展值往返、单调 | pass | `cargo test -p lumicraft-core color::tests` |
| 与 C03 的 sRGB 约定逐位一致（防两套公式漂移） | pass | `cargo test -p lumicraft-io core_srgb_transfer_matches_this_crates_convention` |
| 查表与逐段线性参考在整条轴上一致 | pass | `cargo test -p lumicraft-core lut_equals_the_piecewise_linear_reference_on_the_whole_axis` |
| 中灰抬升、黑白端点原样、灰阶不偏色 | pass | `cargo test -p lumicraft-core rgb_curve_lifts_midtones_and_keeps_both_endpoints` |
| 单通道曲线只改该通道（其它通道逐位不变） | pass | `cargo test -p lumicraft-core channel_curve_touches_only_its_own_channel` |
| 总曲线在通道曲线之前（顺序相反结果不同） | pass | `cargo test -p lumicraft-core rgb_curve_applies_before_the_channel_curve` |
| 扩展值延续端点偏移、负值不被钳平、零点连续 | pass | `cargo test -p lumicraft-core extended_values_keep_the_endpoint_offset_instead_of_clamping` |
| 单调控制点 ⇒ 曲线单调且不过冲 | pass | `cargo test -p lumicraft-core monotone_control_points_give_a_monotone_no_overshoot_curve` |
| 执行顺序：点算子 → 曲线 → 局部增益；alpha 不变 | pass | `cargo test -p lumicraft-core exec::tests::curves_run_after_point_ops_and_before_local_gain` |
| 分带与全幅逐位一致 | pass | `cargo test -p lumicraft-core full_bands_apply_the_same_curves_as_the_full_target` |
| Fit 在曲线之后做面积平均 | pass | `cargo test -p lumicraft-core fit_averages_after_the_curve_not_before_it` |
| 门禁 | pass | `./scripts/check.sh`（fmt／clippy -D warnings／全 workspace 测试／Node 37 条／洁净度） |

## 边界与已知缺口（如实）

- **计划还不带曲线**：`ImagingSnapshot`／`RenderPlan` 没有 `curves` 字段（T06），因此
  `imaging_id` 不含曲线，预览缓存暂时无法区分"有无曲线"。本任务只把算子与采样链接好，
  端到端的"同一确认快照走预览与导出"要等 T06。
- **查表成本**：四条全开约 64 KiB（4097×4 B×4）。它应由计划构建一次、随计划复用；
  T06 接线时要么把它放进计划缓存，要么在预算记账里显式计入，**不要**逐帧重建。
- **负值的语义是本次定的**：端点偏移延伸 + 传递函数符号保持。设计只写了"延续端点偏移、
  保持零点"，这里落成"两端斜率 1 的偏移延伸"，因此抬黑曲线在 0 点两侧连续，
  不会出现 0 附近 0.1 的断崖。若后续要改成别的延伸方式，属于语义变更，要走 `engine_version`。
- **曲线只吃线性工作值**：RAW 与普通图走同一条曲线步骤，曲线不写回显影参数；
  显影缓存键因此不受影响（改曲线只改 `imaging_id`，T06 落实）。
- **没有真实样片证据**：C06-02 的"中灰提升、单通道隔离、透明度不变、延展值不截断"目前
  由合成夹具钉住；真 RAW 的观感验收留给 T11／T12 的主路径。
