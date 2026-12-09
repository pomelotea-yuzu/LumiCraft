# C31 · 实施摘要 24 · T16 合并与归档（2026-12-09）

## 规范合并

- 合并前：`macos-image-pipeline` 与 `2026-12-09-execute-incremental-tiled-rendering` 各自 `--strict` 校验通过。
- C31 增量四个 Requirement／四个 Scenario（C31-01～04）并入 `openspec/specs/macos-image-pipeline/spec.md`，去掉增量 `## ADDED Requirements` 壳；合并后唯一 `## Requirements`、21 Requirement/41 Scenario，严格校验通过。
- 主规范 C25/BR01/C30 分组标题此前已改成非 Requirement 说明文字；未改正文、场景号或历史证据状态。

## 验收与门禁

- T01–T16 全部勾选；判据逐项证据见 `implementation/20`，新增证据见 `implementation/21`–`23`。
- T14 原文手势由 t14（10/10）、t14b（11/11）、t14c（19/19）合起来覆盖，不把单份记录写成完整签收。
- T08 进程级三腿 23/23；真 RAW LUT 轨迹 2/2 本机实跑；T01 基线写入 -97.58%、峰值 -98.75%。
- 全量门禁 `./scripts/check.sh` = `all gates: ok`。

## 未测边界（随归档保留）

- T01 基线是几何解析口径，不是运行时分配器采样；真实读/写字节与峰值按 T13 现有分项账本与同口径探针核对。
- 出片不接块缓存复用：分带会物化整图、Fit 面积平均不能拼块；块复用收益在交互预览（见 `implementation/20`）。
- 不代签 C23/C32/C24。
