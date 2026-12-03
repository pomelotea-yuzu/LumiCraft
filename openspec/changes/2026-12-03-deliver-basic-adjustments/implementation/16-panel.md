# 16 · T16 从 Rust 规格生成右栏

日期：2026-12-03。状态：**T16 完成（规格接线与布局）**。右栏四组 14 个滑块与三个圆盘全部由 Rust 规格生成；范围、步长、单位、分组顺序与源语义不在前端另写。

## 1. 实现

| 位置 | 内容 |
| --- | --- |
| `production.rs` `prod_panel_specs` | 打开照片后返回当前源的面板规格：`sourceKind`、四组（4/4/3/3）与三个圆盘；每项 `key/label/min/max/step/unit/applicable` 全部取自 `lumicraft_core::specs()`，分组、名称、圆盘轴与方向文字也在 Rust 定义。无会话报 `no_session`。 |
| `panel.js`（新） | `panelModel` 只校验并规范化规格；`createPanel` 建 `fieldset`＋具名 `range`（`aria-label`/当前值/复位按钮）与三个圆盘（轴标签＋当前值＋圆面占位），`setValues`/`setDisabled` 统一回填与对比禁用；`formatValue`：EV 两位小数、偏移为 −100…+100。 |
| `production.html` | 主区改为画布＋右栏：`#panel` 固定宽、`overflow-y:auto`（小窗口可滚到「质感」）；移除头部三个旧全局滑块，局部曝光仍独立留在头部。 |
| `production.js` | 开图后 `invoke("prod_panel_specs")` 重建右栏；滑块复用原手势入口（一次拖动＝一个修订）；文档回填走 `syncControlsFrom`，对比态统一禁用；单项复位写零值。 |

启用条件：14 项像素效果已在 T08–T13 全部接通，正式面板才显示并启用这些滑块；圆盘目前只显示方向与当前值，拖动映射由 T17 接入。

## 2. 验证

- **Rust 规格测试**（`panel_specs_generate_four_four_three_three_and_three_discs_for_both_sources`）：普通图与 RAW 都生成 `[4,4,3,3]` 共 14 项、3 个圆盘；key 顺序等于 `C05_KEYS`；每项 min/max/step 与核心规格逐值相等、label 非空、两类源均适用；圆盘轴 key 与设计一致；`sourceKind` 由 Rust 返回。
- **Node 规格接线**（`apps/desktop/src/panel.test.js`，4 条）：两种源的规格都生成 4/4/3/3 与三个圆盘；范围/步长/单位/圆盘轴来自规格；显示格式 EV 两位小数、偏移 −100…+100；`createPanel` 建出 14 个具名滑块与 3 个圆盘，值回填、单项复位回调和对比禁用都生效。
- 门禁：`./scripts/check.sh` 全绿（`artifacts/c05-verification/t16-gate.log`，Node 测试已含 `panel.test.js`）。

## 3. 边界

- 圆盘拖动、死区与完整目标由 T17 实现；手势单一所有者与提交边界由 T18；视口发布与前后对比由 T19——本轮不改变画布手势。
- 真 GUI 的键盘精调、滚动可达与画布／保存／导出入口回归由 T20/T22/T23 在 Release 构建复核。
