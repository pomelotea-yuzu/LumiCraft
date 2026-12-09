# C31 · 实施摘要 13 · 帧消费回执（T08，2026-12-09）

## 本段做了什么

审阅 R02 的 P1：画布帧/比较帧的 `IpcCopy` 租约在函数返回时归还，早于桌面桥真正消费封包；`Response::new` 或命令返回不等于已释放。本段把租约延续到**可观察的前端收包边界**，不改二进制帧格式、画布行为或存档（D3）。

- `service/frame.rs`：`FramePacket::into_parts()` 拆出字节与租约，供桌面桥移交前登记。
- `service/lib.rs`：`EditorService` 新增 `frame_leases`（按请求身份前缀的待确认表）与 `hold_frame`／`hold_lease`／`release_frame`／`frame_lease_outstanding`。同一身份再登记先归还旧租约（迟到请求不泄漏）；错身份/重复 ack 不能释放别人的包。
- `service/compare_flow.rs`：比较帧租约从函数内 `_lease` 改为按 `compare:<session>:<side>:<intent>` 登记，不再随返回释放。
- `tauri/production/preview.rs`：`prod_preview` 在移交字节前按 `preview:<seq>` 登记。
- `tauri/production.rs` + `lib.rs`：新增 `prod_frame_ack(key)` 命令并注册。
- `desktop/frame_ack.js` + `frame_ack.test.js`：收包即确认接缝——在**原始 invoke Promise** 上挂 ack，resolve/reject 都归还，不等外层超时/解码/绘制；外层 `Promise.race` 超时后迟到成功仍确认；完全未应答不发 ack、不提前退租；ack 失败上报供幂等补发。画布帧与并排帧共用同一接缝。
- `production.js`：两处收包点接入 `withFrameAck`。

## 判据 → 结果 → 证据

| 判据 | 结果 | 证据 |
| --- | --- | --- |
| C31-04 命令返回不等于消费，租约活到前端 ack | `pass`（service + JS 层） | `frame_lease_is_held_until_frontend_ack`；`frame_ack.test.js` 5/5 |
| 重复/错归属 ack 不释放别人的包；迟到请求不泄漏 | `pass` | `frame_lease_rehold_releases_previous_lease`、错 key 断言、JS 幂等/错身份测试 |
| 超时后迟到成功仍确认；完全未应答不提前退租 | `pass`（JS 受控顺序） | `frame_ack.test.js` 迟到腿与未应答腿 |
| ack 失败不阻断帧交付 | `pass` | JS `ack 失败不阻断帧交付` 用例 |
| 门禁 | `pass` | `./scripts/check.sh` = `all gates: ok`（Rust 全量 + 109 JS） |

## 在途 / 未做

- 未应答实例的**进程级隔离与恢复**（D3：隔离实例、停新帧接纳、走保存/退出边界、旧进程退出后系统回收租约）未做真机验证；当前后端保留租约、不发 ack 不提前退，符合语义，但完整恢复腿需真 GUI 观察旧进程退出。
- 回执失败后的**幂等补发**已留 `onError` 上报点，自动重试队列未做（C32 生命周期范畴）。
- T01 基准、T07 同句柄重开/重试、T10 正式入口反例、T12/T13 定向组、T15/T16 归档仍未做。
- 不代签 C23/C32/C24。
