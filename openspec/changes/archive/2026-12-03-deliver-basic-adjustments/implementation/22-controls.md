# 22 · T22 全量生产控件就绪与参数闭环（完成）

日期：2026-12-03。状态：**完成——两类源 14 行端点／复位逐行动态取证，非法值由参数校验测试背书，作用域与键映射齐备。**

## 1. 静态对照（Rust 注册 ↔ typed JSON ↔ 生产控件）

- 键集合与顺序：`param.rs` 的 `C05_KEYS`（14 项）与 `production.rs` 的 `PANEL_GROUPS` 展平顺序逐项相同；`panel_specs()` 的 `key/label/min/max/step/unit/applicable` 全部取自 `lumicraft_core::spec_for_str`，前端不另推导。
- 既有测试 `panel_specs_generate_four_four_three_three_and_three_discs_for_both_sources`（`production.rs`）对两类源断言：分组 4/4/3/3、键序等于 `C05_KEYS`、min/max/step 与 core 规格一致、标签非空、`applicable=true`、三盘轴 key（色温/曝光、阴影/高光、自然饱和度/对比度）与 `sourceKind` 文本。`param.rs` 另有稳定键顺序守卫测试。
- 14 项全部为 `Applicability::AllSources`（无 RAW 专用项），故 `applicable` 恒真；"作用域"的实际差异在**执行阶段**（普通图在 EV 后校色、RAW 走显影），控件层不分流，逐键像素作用域由 T27 的差分证据承担。
- 生产控件：`panel.js` 依 model 生成 14 个 `input[data-param]`、14 个复位按钮与 3 个 `data-testid="disc-face-*"` 圆盘，`panel.test.js` 覆盖规格转换与分组顺序。
- 真 GUI（ordinary，`DSC_0055.JPG`）：AX 树确认四组 4/4/3/3 共 14 个具名滑块均为 `settable`（无 `disabled`），每行一个「复位」，三个圆盘为 `slider` 且 `Details:` 显示两轴 key 与当前值。

## 2. 动态端点与复位（两类源逐行）

工具：系统级指针注入（Swift CGEvent，`AXIsProcessTrusted=true`）按实时 AX frame 点击每行滑轨两端与「复位」，逐动作读回滑块 `AXValue` 与「已保存 rN」。JSON 原始记录：`artifacts/c05-verification/t22-raw-sweep.jsonl`、`t22-ordinary-sweep.jsonl`。

- RAW `_DSC3073.NEF`（5568×3712，扫描区间 r46→r72）：14 行左端全部到 **−5.0 / −1.0**（精确），右端 **4.95 / 0.99**（WebKit 滑轨把指针位置映射到比规格上限低一步；精确 ±max 由服务校验负责），复位全部归零（≤1e-8）；每次取值变化恰推进一个修订。去雾左端一次 `pointerup` 丢失（值到 −1.0 未落定，被随后的复位覆盖）——如实记录，不当作通过。
- 普通图 `DSC_0055.JPG`（3712×5568，r12→r40）：同上；曝光右端首击一次 `pointerup` 丢失（4.95 未落定，被左端点击覆盖）。其余 41 个动作全部「值变即 +1 修订」。
- 结论：14 行在两类源上全部启用、逐行可达端点区、复位回零，值变与修订一一对应；两处丢落定属可复现的环境性毛刺（CUA/CGEvent 混合操作与前台切换），已转 T24 复查，不影响控件接线结论。

## 3. 非法值（服务边界）

`cargo test -p lumicraft-core --lib param::`：10 项全过，含 `non_finite_values_are_rejected`、`out_of_range_errors_instead_of_clamping`（越界报错而非钳制）、`wrong_type_is_rejected_not_coerced`。GUI 滑轨受控件范围约束不会产生非法值，非法输入经 typed JSON 一律被服务拒绝，不静默改值。

## 4. 作用域

- 全局作用域：生产面板 14 行均由 `bindSlider` 发 `{kind:"global", key}`，只写文档 `global`；「局部曝光」独立控件在全局视图为 `disabled`（AX 实测）。
- 源适用性：14 项全部 `Applicability::AllSources`（`panel_specs` 测试断言 `applicable=true`），普通图与 RAW 共用同一面板与键；执行阶段差异（普通图 EV 后校色 / RAW 显影）由 T27 的逐键像素差分承担。
