# T01 · 基线与候选冻结

- 源码基线：`eb9e902`（C17 归档）+ 文档提交 `5879f6d`（当前 HEAD）。本轮改动前工作树干净。
- 工具链：rustc/cargo 1.99.1、node v22.23.4、macOS。Cargo target 清单冻结在 `artifacts/refactor-verification/discovery/cargo-metadata.json`。
- 基线 Release：`npm --prefix apps/desktop run build:release`（`tauri build --no-bundle`），二进制 `artifacts/refactor-verification/bin/baseline/lumicraft-desktop-proto`，sha256 `5dcf9d893f8d2123f6b5ae560ccc5acedde15b3dfe5488575cc59d2334cfd172`，日志 `artifacts/refactor-verification/build-baseline.log`。
- 输入：复制 UI03 A/B/C 组到 `artifacts/refactor-verification/fixtures/group/`（只读复用，未覆盖历史证据）。隔离 HOME 与导出目录在 `artifacts/refactor-verification/gui/baseline/run/`。
- 短真机轨迹：复用 UI03 脚本的基线副本 `artifacts/refactor-verification/gui/baseline_gui.py`，960×640 内容区、真实键盘/指针和原生目录面板，16/16 通过；日志 `artifacts/refactor-verification/gui/baseline-gui.log`，原始记录 `gui/baseline/run/gui.json`。A/B 成片独立留在 `gui/baseline/run/exports/`，作为 T06 前后 Release 读回基线。
- 测试发现：默认与 `--ignored` 清单在 `artifacts/refactor-verification/discovery/baseline/`，覆盖三个库的 lib 与 74 个集成 target；`collect.sh` 可原样复跑，最终 `discovery fail=0`。首次运行在 `lumicraft-service` 命中陈旧增量缓存造成的假编译错误，`cargo clean -p lumicraft-core -p lumicraft-service` 后重跑通过；不修改源码，不把缓存错误记为产品缺陷。
- 候选表：沿用设计 D2 的 26 项结论，逐批在 `02`–`05` 记录拆/留与测试映射；脚本与 `artifacts/` 验证脚本只盘点，不搬家、不重生成夹具。
