# UI03 实施摘要（2026-12-11）

状态：**T01–T12 完成**，UI03-01～04 均由定向自动化与一条 960×640 Release 真 GUI 串测通过；全仓门禁通过。原始证据见 [artifacts/ui03-verification](../../../../../artifacts/ui03-verification/README.md)，构建身份见 [build-identity.json](../../../../../artifacts/ui03-verification/build-identity.json)。T13（规范并入与归档）另记。

## 判据 → 结果 → 证据

| 判据 | 结果 | 证据 |
| --- | --- | --- |
| UI03-01 组内浏览不中断勾选或键盘 | `pass` | 真 GUI：A/B 勾选计数 0→2、网格打开落点、`Esc` 收起、切图后状态；`gui.json` 的 `ui03-01_*` 4 项。定向：`workspace_ui.test.js`（同组激活保留相交勾选、换组清空、失败只标对应卡片）、`focus_scope.test.js`（Tab/Esc 最上层隔离、网格初始焦点）。 |
| UI03-02 来源也被勾选时只把字段同步给明确目标 | `pass` | 真 GUI：A 确认 EV≈0.9，同步确认窗显示来源 A/目标 B 与「默认方案（无存档）」，同步回执「已保存 1／无变化 0／跳过 0／失败 0」；只读 SQLite 核对 A/B 两行 EV 均为 0.9000001，B 有独立方案与已初始化指针。`gui.json` 的 `ui03-02_*` 3 项。定向：`ui03_contracts.rs` 的 R01（错来源/错绑定/空方案头均拒绝）、R02（夹带源/缺项整单拒绝）、R03（无档首存建指针）、R04（只读预查保留行）、`sync_confirm.test.js`（方案选择与严格请求）。 |
| UI03-03 可见范围与位置共同确认后才出片 | `pass` | 真 GUI：所选范围含 A/B 两行，选目录后**仍无成片且面板显示位置**，再次点「导出 2 张」才提交；目录恰好两份成片（A-wave 320×192、B-sample 5568×3712 原尺寸），C 未出票。`gui.json` 的 `ui03-03_*` 3 项。定向：`ui03_contracts.rs` R05（错当前图/错绑定/过期 token 不立批）、`export_ui.test.js`（混合清单范围/可处理/不可用三项计数与「确认导出」文案）、`export_controller.test.js`（两步流程、准备中不提交、迟到/取消不改新面板）。 |
| UI03-04 切图续修与结果按原批次归属 | `pass` | 真 GUI：提交后切到 C，任务入口可见同批 A/B 已发布与成片名；成片按 A/B 命名、C 未进票。`gui.json` 的 `ui03-04_*` 4 项。定向：`task_panel.test.js`（状态区分、权威 retryable、迟到/空回包门禁、同步五类分开）、`ui03_contracts.rs` R06（失败尝试失配不改状态）、R07（退役重试保留整批两行、其他失败项原票仍在）、wire（retryable 由权威状态投影）。 |

## 正式构建与启动

- 二进制：`artifacts/ui03-verification/bin/ui03/lumicraft-desktop-proto`，sha256 `16494c1a90c7d5cfc5c253b462f822b71d877992e22489b4c80e7d4ca5ab20e8`，构建于基线 `e24477e` + 本轮改动。
- 真 GUI 用隔离 `HOME`、`LUMICRAFT_DEV=1`、`LUMICRAFT_AUTOWORKSPACE`（A/B/C 组图），960×640 内容区经 `innerWidth/innerHeight` 实测校准；原生目录面板用 ⌘⇧G 精确路径输入，真实键盘/指针，不以 AX 外框代替取尺。
- 真 GUI 脚本：`artifacts/ui03-verification/gui/ui03_gui.py`（本机辅助功能授权下复跑；脚本本体在 artifacts 内，证据以 `gui/run/gui.json` 为准）。报告 `16/16 passed`。
- 全仓门禁：`./scripts/check.sh`（fmt、clippy `-D warnings`、cargo test、164 项 node 测试）`all gates: ok`。

## 契约落点（正式入口）

- **同步**：`SyncRequest.source_confirmation`（来源照片/绑定摘要/激活/上下文/方案/修订/token）与 `SyncTargetChoice.expectation`（Exact{方案,修订,token} 或 NoRecord，另带目标绑定摘要）在 `sync.rs::sync_begin_inner` 逐字段核对，装批短锁内重验；准备按 `expected_sha256` 与确切头复核，写事务走 `save_exact_variant_checked`（修订+token 同条件、取回同一行）或 `save_variant_no_record`（同事务建默认方案及唯一初始指针）。旧内部夹具缺省字段仍走兼容路径。
- **只读预查**：`sync.rs::sync_precheck` + `prod_sync_precheck` 只做分块摘要与同快照方案头，不读整组像素、不写库、不占批位。
- **出片 Current**：`BatchExportRequest.current_confirmation` 在 `verify_current_identity` 核对实际当前图、绑定、激活、上下文、方案与确切修订；装批前短锁重验，缺参不回读活态。
- **重试**：`prod_export_retry` 携带 `expectedAttempt`；在办与退役两路在初读和最终锁内核对，且只在可派工条件成立时改行；`ActiveBatch.retained_tickets` 使退役重试保留整批结果与其他有效原票；wire 增 `retryable` 权威投影。
- **前端**：`export_controller.js` 拆成「选择文件夹…（只回填）」与「导出 N 张／确认导出（提交）」两步，混合清单不承诺件数；`workspace_ui.js` 的 `adoptActivation` 保留同组勾选；`focus_scope.js`/`sync_confirm.js`/`task_panel.js` 为可复跑纯逻辑。

## 边界与未测项

- 真 GUI 本轮只跑一条窄窗串测；**未**重演可控竞态、启动失败回收、发布故障／原票换目录出片（C24-03）、性能与 20 张压力（C23）。这些由 T09/T10 定向测试与既有 C11/FIX05/C32 证据承担，不因本轮改判。
- 门禁中 `c13_local_lut::compare_sides_keep_their_own_lut_bindings` 曾在全量并行下偶发失败（约 1/5）；已在干净基线 `e24477e` 的独立 worktree 复现同样偶发（单独跑 5/5 通过），确认为既有并行时序 flake，非本轮改动引入。最终 `./scripts/check.sh` 全绿。
- 本轮未部署、未 push、未打 tag；T13 规范并入与归档已完成。
