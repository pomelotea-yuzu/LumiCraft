# apps/desktop · Tauri 应用（M5）

当前为占位目录。M5 之前不引入 Tauri 依赖，避免骨架阶段被前端工具链拖慢。

计划结构：

```
apps/desktop/
  src-tauri/        # Rust：命令注册、状态、事件转发，业务全部调用 lumicraft-core
  src/              # 前端：参数面板、预览、导出队列
  package.json
```

约定：

- Tauri command 与 MCP 工具同名同参（例如 `params.set`、`export.start`）。
- 业务逻辑不得写在前端或 command 内，只做传输与展示。
- 长任务统一 `task_id + 进度事件`。
