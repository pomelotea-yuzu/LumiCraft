# C31 · 实施摘要 23 · T14c 完整手势与 T08 进程级三腿（2026-12-09）

## T14c：当前构建的 T14 原文手势

用提交 `fb4aaf9` 的 Release `.app`（`artifacts/c31-verification/t08/clean/.../LumiCraft.app`）和隔离数据根，补齐此前只做到平移/强度手势的主路径：

- 离线检测 → 唯一候选 → 显式「应用选择」→ 确认人物区，存档 `masks=1`、`has_person=true`；
- 局部工具切「画笔」做真实按下/拖动/松手修边，修订 `r0 → r2`；
- 切回「调整」→「风格」→ 导入本机合成 `.cube` → 选中试用 → 「应用 LUT」，存档 `revision=3` 且同档含人物与 LUT；
- 进程重开后人物与 LUT 均恢复；截图 `artifacts/c31-verification/t14c/gui-after-full-path.png`。

结果 **19/19**（`artifacts/c31-verification/t14c/gui.json`）。像素对照与成片读回由 T12 自动化覆盖，不在 GUI 重复。

## T08：帧从未应答的进程级隔离与恢复

三腿真 GUI（`artifacts/c31-verification/t08/gui.json`，**23/23**）：

1. 干净构建正常交付合法帧：前端 `draw=1`，后端帧回执 `quarantined=false`、`frameLeaseOutstanding=1`；
2. 注入断点构建让后端照常登记租约但原始 `invoke` Promise 永不 settle：后端产出帧、前端 `draw=0`；15s 外层超时触发 `frame_quarantine` 回执（`already=false`、`outstanding=1`），后续帧被 `service.frame.quarantined` 拒绝、不再产出新帧；截图 `hang-quarantine.png`；
3. 旧进程实际退出（returncode `-15`）后，用同一数据根启动干净构建：`draw=1`、新帧 `quarantined=false`，不再出现隔离错误；截图 `recovered-frame.png`。

注入只改 gitignored 的 `vendor-core.js`（只在后端调用后挂住第一次 `prod_preview`）；构建后与母版逐字一致。两包二进制哈希不同是因为前端嵌入 Rust 二进制，不是 Rust 源码差异。`frame_quarantine` 与 `c12-preview.jsonl` 新字段是落盘判据，界面提示可能被排队帧的拒绝文案覆盖，不把截图存在性当唯一证据。

## 边界

- 比较帧没有独立外层超时；共用同一 ack 接缝与同一隔离命令，实例门由画布帧的未应答判定触发。
- 不代签 C23/C32/C24。
