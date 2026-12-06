# FIX03 · 拆分服务层出片执行，保持现有行为

## Why

[Q-007](../../../docs/engineering/quality-backlog.md#当前待办) 是实现质量挂账，不是已确认的出片故障。BR03 归档后的 `lumicraft-service/src/lib.rs` 共 3,804 行；仅出片执行就与开图、确认账本、预览、缓存和保存混在同一入口文件。今后定位任务重验、PNG／JPEG 编码或发布失败，应能从一个专用模块找到整条执行链，而不是在服务根文件里按步骤拼找。

## What Changes

本轮仅把 `EditorService` 的旧单张执行和 C11 冻结票执行，以及两者用到的出片专用辅助搬进 service 私有模块。单张与批量的接纳、调度和重试不重排；公开方法和类型的路径、成像与安全发布行为不变。以 [FIX03-01～04](specs/export-workflow/spec.md) 验收，不设行数指标。

## 不做

只允许随迁移补定点自动化及仅测试构建的同步探针，不新增生产执行钩子。不拆桌面 JS、Tauri 或成像引擎，不抽象通用任务框架，不合并两条出片编排，不改参数、算法、颜色、编码规格、预算额度、错误合同或文件发布实现；不补 BR03 明确留给 C14／C18 的分析结果持久化和带蒙版出片。不是首发放行或全格式／RAW／GUI 重验，不改变历史未验状态。

## 前置与预算

以已归档的 [BR03](../archive/2026-12-06-align-analysis-results/HANDOFF.md) 为现行基线，保留 [BR01](../archive/2026-12-06-preserve-v1-imaging-plan/HANDOFF.md) 的共享成像和 [BR02](../archive/2026-12-06-bind-and-freeze-external-inputs/HANDOFF.md) 的冻结输入。提案审阅和实施分别授权。本轮预计单人 **1–2 个工作日、约 2–4.5 万模型 token**，含实施前基线、迁移、定向回归和最终门禁。若必须改变生产编排或新增生产测试接缝，或定点证据超出本次只测既有边界的范围，按[工作流](../../../docs/development/workflow.md)先停下来重估，不缩减必验。
