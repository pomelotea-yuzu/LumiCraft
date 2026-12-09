# C31 · 实施摘要 21 · 未应答帧的实例隔离闸门（T08，2026-12-09）

## 补的缺口

`implementation/13` 只做到「未 ack 不退租」；审阅 C31-R02 要求的「完全未应答时停止该实例的新帧接纳」没有落点。本段补上服务层闸门与桌面接缝，不提前退租、不改帧格式、不新增调度状态。

- `ServiceError::FrameQuarantined`（稳定码 `service.frame.quarantined`）：隔离后的帧入口拒绝。
- `EditorService`：新增 `frame_quarantined: AtomicBool`、`quarantine_frames()`（幂等，只置位不复位）、`frames_quarantined()`（只读）。
- `prod_preview` 与 `prod_variant_compare_frame` 入口共用隔离门；已隔离的实例不再产出新帧。
- 新增只读命令 `prod_frame_gate_status`（`quarantined`、`outstanding`）供恢复腿核对旧进程未早退租；`prod_frame_quarantine` 由前端在确认真实未应答后调用。
- `frame_ack.js` 维护 `pendingFrames`：原始 Promise 收包/拒绝即清除；`hasPendingFrame(prefix)` 让外层超时区分「迟到成功」与「从未应答」。`production.js` 的 15s 外层超时只在 `preview:` 仍 pending 时隔离本实例并给出明确提示；迟到成功仍按原路径 ack、交付。

## 判据 → 结果 → 证据

| 判据 | 结果 | 证据 |
| --- | --- | --- |
| 未应答不早退租 | `pass` | `frame_accounting.rs::unanswered_frame_quarantines_instance_without_releasing_lease`：隔离后 `ipc_copy` 与 `frame_lease_outstanding()` 不变 |
| 停新帧接纳、幂等 | `pass` | 同上：`quarantine_frames()` 首次 false、再次 true；`FrameQuarantined` 稳定码；两个正式帧命令入口检查 |
| 新实例不接受旧回执 | `pass`（服务层） | 同上：新 `EditorService` 干净启动，旧 ack key 归还返回 false |
| 迟到成功仍确认 | `pass` | `frame_ack.test.js` 共 7/7（新增 `hasPendingFrame` 前缀与清除用例） |
| 门禁 | `pass` | `./scripts/check.sh` = `all gates: ok` |

## 在途 / 未做

- 进程级真 GUI 三腿（正常消费、迟到成功、完全未应答后旧进程退出、新实例交付合法帧）待用当前构建 `.app` 与注入断点的验证包完成。
- 比较帧没有独立外层超时；其回执共用同一接缝与同一隔离命令，实例级隔离由画布帧的未应答判定触发。
- 不代签 C23/C32/C24。
