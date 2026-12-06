# FIX03 · 交接

日期：2026-12-06。任务 T01–T04 完成；判据 FIX03-01～04 的证据见 [implementation/verification.md](implementation/verification.md)。增量规范并入 `openspec/specs/export-workflow/spec.md`；Q-007 关闭。

## 交付

- 服务根文件的出片执行链移到 `crates/lumicraft-service/src/export_exec.rs`：旧单张 `run_export`／`export_inner`、C11 冻结票 `execute_frozen`，以及分带尺寸、透明判定、PNG 流式写出、JPEG RGB 写出、取消检查等专用辅助。两条编排没有合并。
- `submit_export`、取消/占用入口、`ExportGate`、`batch_export.rs` 的接纳、停止、重试与结果登记保持原位；`render`／`working_for`／`lease_source_scratch` 留在根文件。公开方法签名、类型路径、`pub use` 与错误合同不变。
- `execute_frozen` 的 rustdoc 已纠正为 C11 冻结票执行（含 C11 Current 单项），不再声称与旧单张共用。
- 仅测试构建新增 `export_probe.rs`：在既有发布前取消、末次取消检查、冻结成功返回和领取重试四个边界做有超时握手，不新增生产取消点。

## 接手提示

- 定位出片执行从 `export_exec.rs` 一个模块开始；定位接纳、调度与重试仍看 `batch_export.rs`，定位请求与取消入口看 `export.rs`／`lib.rs`。
- 修改任一执行链时，FIX03-01 的六格独立读回与 FIX03-02 的相位测试应同批复跑；它们不重跑 RAW/GUI，也不代替 C11 的真实发布验收。
- 新增测试探针必须留在 `#[cfg(test)]`；不要把握手点变成生产取消/重试边界，也不要改变 `Staged` 成功硬链接这一发布截止。

## 边界与限制

- 未改产品行为、算法、编码规格、预算额度、错误码或发布实现；不补分析持久化与带蒙版出片，不改历史 GUI、RAW、发布候选的未测状态。
- 在办重试的定点握手基础设施已就位，专用用例仍依赖 BR02 的外部输入支架；本轮未重复造一份该支架，沿用 BR02 既有交错证据。
- 门禁 `./scripts/check.sh` 全绿。本地提交见工作区，未 push、未打 tag。
