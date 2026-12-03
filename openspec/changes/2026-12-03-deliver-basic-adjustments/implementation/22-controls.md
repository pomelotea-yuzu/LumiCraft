# 22 · T22 全量生产控件就绪与参数闭环（进行中）

日期：2026-12-03。状态：**进行中——静态对照与普通图启用状态已取证；动态端点／复位／非法值与 RAW 未执行，不勾选。**

## 1. 静态对照（Rust 注册 ↔ typed JSON ↔ 生产控件）

- 键集合与顺序：`param.rs` 的 `C05_KEYS`（14 项）与 `production.rs` 的 `PANEL_GROUPS` 展平顺序逐项相同；`panel_specs()` 的 `key/label/min/max/step/unit/applicable` 全部取自 `lumicraft_core::spec_for_str`，前端不另推导。
- 既有测试 `panel_specs_generate_four_four_three_three_and_three_discs_for_both_sources`（`production.rs`）对两类源断言：分组 4/4/3/3、键序等于 `C05_KEYS`、min/max/step 与 core 规格一致、标签非空、`applicable=true`、三盘轴 key（色温/曝光、阴影/高光、自然饱和度/对比度）与 `sourceKind` 文本。`param.rs` 另有稳定键顺序守卫测试。
- 14 项全部为 `Applicability::AllSources`（无 RAW 专用项），故 `applicable` 恒真；"作用域"的实际差异在**执行阶段**（普通图在 EV 后校色、RAW 走显影），控件层不分流，逐键像素作用域由 T27 的差分证据承担。
- 生产控件：`panel.js` 依 model 生成 14 个 `input[data-param]`、14 个复位按钮与 3 个 `data-testid="disc-face-*"` 圆盘，`panel.test.js` 覆盖规格转换与分组顺序。
- 真 GUI（ordinary，`DSC_0055.JPG`）：AX 树确认四组 4/4/3/3 共 14 个具名滑块均为 `settable`（无 `disabled`），每行一个「复位」，三个圆盘为 `slider` 且 `Details:` 显示两轴 key 与当前值。

## 2. 未完成（因此未勾）

- 动态证据：两类源 14 行端点（−5/+5、−1/+1）与复位、非法值拒绝、修订与像素对应；需真 GUI 逐行操作并记录。
- RAW 生产页尚未打开核对；两部分完成后按 `tasks.md` T22 的判据复核勾选。
