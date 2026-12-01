# openspec/specs/ · 能力规范

能力规范按 `<capability>/spec.md` 组织，由归档 change 的增量并入。当前包含：

- [desktop-editing-feasibility](desktop-editing-feasibility/spec.md)：Tauri 画布、预览调度、后台导出与 Nikon RAW 显影的验证口径与实测结论（来自已归档的 `2026-12-01-validate-tauri-editing-pipeline`，仅 macOS 已测组合）。
- [adjustment-dial-validation](adjustment-dial-validation/spec.md)：三只圆盘与六滑块的机械、像素、键盘与本人 A/B 实图验证口径及结论（来自已归档的 `2026-12-01-validate-adjustment-dials`，Safari 27.2 单人实测）。

约定：

- 每条 `Requirement` 必须可验证；`Scenario` 用 `WHEN/THEN`。
- 未测状态写 `untested`，不因为并入主 specs 改判。
- 规范与源码冲突时以源码为准，并开 change 修正规范。
