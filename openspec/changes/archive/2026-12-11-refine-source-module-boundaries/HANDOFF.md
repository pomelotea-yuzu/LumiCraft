# 源码模块边界整理 · 交接

**结论：** T01–T06 完成，四条判据 SC-01～04 有实施证据，最终门禁全绿；增量规范已并入 `openspec/specs/desktop-editor-shell/spec.md`，本 Change 归档。

## 接手读什么

- `implementation/01-baseline.md`：基线、输入、Release 身份与测试发现。
- `implementation/02-desktop.md`～`04-core-io.md`：分批边界、真实入口与已知限制。
- `implementation/05-tests-tools.md`、`06-verification.md`：发现映射、探针复跑、最终门禁与波动记录。
- 本机证据：`artifacts/refactor-verification/`；最终二进制 `bin/desktop/lumicraft-desktop-proto`，sha256 `d90280f832558086e884055491a26d5e7e6f5fde7306f1a3f8f2728ffae51974`。

## 交接点

- 桌面：`production.js` 只做装配与路由；离页、任务、组图视图、覆盖层、帧交付分别由五个模块持有各自状态。修改相应流程先读控制器，不要再把专属状态加回页面。
- 服务：`lib.rs` 只保留装配与权威状态；预设/帧租约、批导接纳/驱动/重试、迁移/建表、皮肤/美妆服务仲裁各有私有子模块。存档事务所有者与发布点未搬。
- Core/I/O：`ImageRecipe` 与 `RenderPlan` 的 impl 分在 `plan/recipe.rs`、`plan/target.rs`；纯取样在 `exec/sampling.rs`；迁出的同文件测试仍在原模块 `#[cfg(test)] mod tests` 路径下。

## 保留边界

- 未改变公开 API、IPC、存档格式、渲染/发布语义，也不把此 Change 设为 C18/C22 前置或 C23/C24 放行证据。
- 真 GUI 覆盖 UI03 短分支；首次全门禁出现一次并行 LUT 测试波动，单独与全量重跑均通过，详见 `06-verification.md`。
