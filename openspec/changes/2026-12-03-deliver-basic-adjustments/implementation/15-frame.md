# 15 · T15 预览封包边界计账

日期：2026-12-03。状态：**T15 完成（编辑侧边界计账）**。PreviewFrame 与 IpcCopy 各在真实分配前预留、随最后一个持有者归还；Tauri 预览不再克隆整帧；诊断快照新增 IPC 峰值。

## 1. 实现

| 位置 | 内容 |
| --- | --- |
| `lib.rs` `execute_preview` | 按实际交付尺寸（f32 工作图 → sRGB8 前）申请 `PreviewFrame` 租约，再转像素；租约放进帧（`Arc<BudgetLease>`），克隆帧共享同一租约，最后一帧释放才归还。尺寸换算 checked，失败不留占用。 |
| `preview.rs` `PreviewFrame` | 新增 `lease`；手写 `PartialEq` 只比较协议字段，克隆保留租约。 |
| `frame.rs` `encode_leased`／`FramePacket` | 先序列化元数据并核对长度，按 `4 + meta + pixels` 申请 `IpcCopy`，再分配封包字节；租约随 `FramePacket` 活到调用方交出响应。旧 `encode` 保留给离线测试。 |
| `lib.rs` `encode_frame` | 服务入口，供 Tauri 预览调用。 |
| `production.rs` `prod_preview` | 帧按值交还状态机并从 `FrameAccepted` 取回，**删除整帧 clone**；封包用 `encode_frame`，字节移交给 `Response` 时租约仍在；失败路径先交还票据再报错。 |
| `budget.rs`／诊断 | `BudgetSnapshot` 新增 `peak_ipc`；`prod_diagnostics` 落盘 `peakIpcCopy`（既有 `memoryScope`／`ipcClockScope` 标明进程外未知边界）。 |

## 2. 验证

`crates/lumicraft-service/tests/frame_accounting.rs`（2 条）：

- **PreviewFrame**：执行后 `budget.preview_frame == 帧像素字节`；克隆仍在时释放原帧**不归还**，最后一个持有者释放后归零；`max_frame_bytes=1` 时分配前拒绝且占用为 0。
- **IpcCopy**：`encode_frame` 后 `ipc_copy == 封包长度`、`peak_ipc ≥ 长度`，包释放后归零；`max_ipc_bytes=1` 时拒绝于分配前、占用为 0。
- 帧与封包的峰值可由 `prod_diagnostics` 的 `peakFrame/peakIpcCopy` 交叉核对（既有 W07 落盘路径）。
- 既有 `exit_export_injection`（帧预算拒绝不影响编辑）、`matrix_e2e` 与全部门禁通过。
- 门禁：`./scripts/check.sh` 全绿（`artifacts/c05-verification/t15-gate.log`）。

## 3. 边界

- 完整预览交错（旧物理槽、封包拒绝提升待办、A→B→C 屏障）由 T32 复跑；本轮只完成边界计账与去克隆。
- WebView／Tauri 交接后的平台侧占用不在进程内计数范围，诊断以 `ipcClockScope` 标明未知。
