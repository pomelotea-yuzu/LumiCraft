# openspec/specs/ · 能力规范

能力规范按 `<capability>/spec.md` 组织，由归档 change 的增量并入。当前为空，随 M0 归档后新增 `engine-core`。

约定：

- 每条 `Requirement` 必须可验证；`Scenario` 用 `WHEN/THEN`。
- 未测状态写 `untested`，不因为并入主 specs 改判。
- 规范与源码冲突时以源码为准，并开 change 修正规范。
