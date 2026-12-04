# 05 · 颜色混合算子（T05）

日期：2026-12-04。范围：D2／C06-03。不含计划字段与 `imaging_id`（T06）、右栏面板（T10）。
颜色混合**不改** RAW 显影参数、不碰 alpha、不重写扩展工作值。

## 做了什么

- `core/src/mix.rs`：`ColorMixOps`。
  - **只混合夹住输入色相的两个相邻中心**：八个中心（0/30/60/120/180/240/280/320°）把环切成
    八段，段内位置经 `smoothstep` 得到上邻权重、`1 − w` 给下邻——权重互补、两端导数为 0，
    所以八个交界与 320°→0° 的回绕都没有折角。单测直接在每个交界两侧 ±0.001° 取值对拍。
  - **三轴一次应用**：色相偏移（度）、饱和度与明度（÷100 变比例）用同一组权重合成一个有效
    调整，再对像素施加一次。`+/−100` 用"按剩余量变动"（`v + (1−v)·k` / `v·(1+k)`），
    恰好抵达 0 或 1，不先冲出去再钳回。
  - **低色度衰减**：以 sRGB 代理的 `max − min` 作闸门，0 到 0.10 用同一条平滑曲线升到全效。
    灰的色度为 0 → 直接返回（连编码往返都不做）；近黑近白随色度连续趋零。
  - **差值回写**：H/S/L 在钳到 0…1 的 sRGB 代理上求，反解回码值后只把**线性增量**加回工作值。
    0…1 之外的扩展值不被代理覆写，负分量保持符号，alpha 不参与。
  - 全中性（含只把某一域设回零）时 `from_mix` 返回 `None`，执行侧走旁路。
- `exec.rs`：`SampleStage` 增 `mix` 槽，采样顺序固定为 **C05 点算子 → 质感 → 曲线 → 颜色混合
  → 局部增益**，四条采样路径（1:1 取片、1:1 带质感、Fit 面积平均、Fit 带质感）都接上；
  `apply_curves`／`apply_curves_rgba` 合并成 `apply_color`／`apply_color_rgba`，两个算子由同一处
  按固定次序调用，调用方无从调换。
- 新增 `ColorSteps`（`curves` + `mix`）与 `execute_plan_with_steps`／
  `execute_full_band_with_steps`：预览、100% 与分带导出走同一条入口。T04 的
  `execute_plan_with_curves`／`execute_full_band_with_curves` 保留为一句话包装，行为不变。
  T06 把两者收进计划后，这几个入口由计划携带的步进取代。

## 证据（判据 → 结果 → 命令）

| 判据 | 结果 | 命令／用例 |
| --- | --- | --- |
| 全中性旁路；只调一域时非相邻色块逐位不变 | pass | `cargo test -p lumicraft-core mix::tests::neutral_mix_is_bypassed_and_one_band_activates` |
| 色相中心与文档 `HueBand` 一致（防两套环漂移） | pass | `cargo test -p lumicraft-core mix::tests::hue_centers_match_the_document_ring` |
| 闸门：灰为 0、满色度处为 1、全程单调 | pass | `cargo test -p lumicraft-core mix::tests::chroma_gate_is_zero_at_gray_and_full_at_the_knee` |
| 蓝天加饱和只动蓝色域、明度不漂、色相不跑 | pass | `cargo test -p lumicraft-core mix::tests::sky_blue_saturates_on_the_blue_band_only` |
| 色相偏移方向：蓝色域 ±30° 正好落在 270°/210° | pass | `cargo test -p lumicraft-core mix::tests::hue_shift_moves_blue_toward_purple_and_back` |
| 明度双向；−100 走到 0 不翻侧 | pass | `cargo test -p lumicraft-core mix::tests::lightness_axes_move_toward_white_and_black` |
| 灰逐位不变；近黑/近白效果远小于满色度 | pass | `cargo test -p lumicraft-core mix::tests::gray_and_near_extremes_are_inert` |
| 八个交界 + 红点回绕无台阶（±0.001° 对拍） | pass | `cargo test -p lumicraft-core mix::tests::band_weights_are_continuous_across_every_boundary_and_the_red_wrap` |
| 两相邻域同一权重合成一次：+100 到位 100，不叠成两倍 | pass | `cargo test -p lumicraft-core mix::tests::adjacent_bands_share_one_weighted_adjustment` |
| 单域效果随离开中心平滑归零，邻心处完全让位 | pass | `cargo test -p lumicraft-core mix::tests::single_band_effect_ramps_down_toward_the_neighbour_boundary` |
| 三轴一次应用；扩展值不被覆写、负值不被钳平 | pass | `cargo test -p lumicraft-core mix::tests::three_axes_are_applied_once_from_the_original_hue_and_extended_values_survive` |
| 每个色域都不碰 120° 外的色块 | pass | `cargo test -p lumicraft-core mix::tests::each_band_leaves_the_far_side_of_the_ring_alone` |
| 执行顺序：曲线 → 混合 → 局部增益；alpha 不变；两种次序可分 | pass | `cargo test -p lumicraft-core exec::tests::color_mix_runs_after_curves_and_before_local_gain` |
| 分带与全幅逐位一致 | pass | `cargo test -p lumicraft-core exec::tests::full_bands_apply_the_same_mix_as_the_full_target` |
| 全零走旁路，与裸计划逐位相同 | pass | `cargo test -p lumicraft-core exec::tests::neutral_steps_match_the_baseline_execution` |
| Fit 在混合之后做面积平均 | pass | `cargo test -p lumicraft-core exec::tests::fit_averages_after_the_mix_not_before_it` |
| 门禁 | pass | `./scripts/check.sh`（fmt／clippy -D warnings／全 workspace 测试／Node 37 条／洁净度） |

## 边界与已知缺口（如实）

- **计划还不带颜色混合**：`ImagingSnapshot`／`RenderPlan` 没有 `mix` 字段（T06），`imaging_id`
  也不含它，预览缓存暂时无法区分"有无颜色混合"。本任务只把算子与采样链接好，端到端的
  "同一确认快照走预览与导出"仍要等 T06。
- **HSL 是 sRGB 代理上的 HSL**，不是感知均匀空间：设计 §D2 就是这么定的，好处是量值语义稳定、
  与曲线共用同一套码值约定；代价是大色相偏移时明度观感会跟着变一点。换空间属于语义变更。
- **闸门拐点 0.10 与 ±30°/±100 的量纲**写在算子里，与文档校验常量分开：前者是成像语义，
  后者是存档校验。改拐点等于改观感，要走 `engine_version`。
- **成本**：每像素最多六次幂函数（编码 + 反解），只在色度过闸门且有效调整非零时发生；灰与
  环外色块提前返回。CPU 参考路径可接受，GPU 侧留给后续切片。
- **没有真实样片证据**：C06-03 的"蓝天只按蓝色域响应、过渡无跳变"目前由合成色块钉住，
  真 RAW 的观感验收留给 T11／T12 的主路径。
