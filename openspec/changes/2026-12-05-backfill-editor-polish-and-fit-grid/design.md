# FIX01 · 已实施的决策与边界

- **D1｜呈现与照片编辑隔离。** 以 [UI01 D6](../archive/2026-12-04-deliver-desktop-editor-shell/design.md#d6--视觉刷新与两套外观2026-12-05-实施中补充) 为实现出处：亮／暗只切换壳层呈现，单一 `lumicraft.theme` 保存本机选择，画布同时保持中性深灰；原生滑块和现有编辑路径留用。增量只固化可观察契约，不把色值或 CSS 写成永久 API。
- **D2｜适窗面积权重完整分配。** 以 [UI01 网格调查 §8](../archive/2026-12-04-deliver-desktop-editor-shell/implementation/08-handoff-grid-artifact.md) 为实现出处：旧散射每个源样本只记录一个输出槽，跨输出像素时覆盖先前权重，预乘 alpha 便周期性下陷。修复在零角与旋转的适窗路径保留两个相邻输出区间的分量，并以已有面积权重执行，不用强置 alpha=1 掩盖透明边界，也不改邻域算子。
- **D3｜证据跟着实际版本。** 历史门禁和实机记录只支持实施当时的口径；本次审阅仅对照提交、已归档记录、规范增量与证据可达性。不中途回填日期，不改旧归档原文，不拿视觉截图代表真 RAW 的逐像素对照。
- **归档兼容。** 为既有 `basic-adjustments` 主规范补齐 OpenSpec 的 `Purpose` / `Requirements` 外层标题，保留正文原行为；否则增量虽能验证，归档时找不到目标 Requirement。
