# 提案：建立 M0 骨架

日期：2026-11-29。状态：活动，未审阅。

## 问题

仓库目前只有目录与占位 crate，还没有可执行的"导入 → 调色 → 导出"闭环，无法验证参数模型与 op IR 是否成立。

## 目标

- 建立可运行的 CPU 后端最小闭环：读入一张图、应用曝光/对比、导出 PNG/JPEG。
- 验证 `ParamSpec → ParamSet → Effect → Op → Backend` 这条链路。
- 门禁与 CI 可跑通。

## 范围

- `lumicraft-core`：参数、op、管线、CPU 后端（曝光/对比先实现）。
- `lumicraft-io`：PNG/JPEG 解码与编码。
- `lumicraft-cli`：`lumicraft run <in> <out> --exposure 0.5`。
- `scripts/check.sh`、CI、pre-commit。

## 不做

- GPU 后端、Tauri 壳、MCP、磨皮、AI。
- 色彩管理与 ICC（M1 再议）。

## 验收

- 一张 24MP 图完成导入与导出，输出可被系统预览打开。
- `./scripts/check.sh` 通过。
- 参数越界时返回明确错误，不静默钳制。
