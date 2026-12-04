# 29 · T29 100% 与无损 PNG 像素对照

日期：2026-12-04。状态：**T29 完成**。两类源与合成半透明夹具的 100% 票据与确认导出逐通道差 0；真 GUI 从存档恢复同一确认状态后导出的 PNG 与服务导出**逐字节一致**。服务侧新增 `pixel_parity.rs`（`#[ignore]`，证据 `artifacts/c05-verification/t29-service.log`）与 GUI 驱动 `tools/t29-gui.py`（过程记录 `t29-gui.jsonl`，含失败尝试的诚实留痕）。

## 1. 服务层（`pixel_parity_tickets_exports_and_gui_archive`，全过）

确认状态＝盘值（普通图：曝光 0.8／色温 0.3／对比度 0.25／自然饱和度 0.3／纹理 0.5；RAW：曝光 0.5／色温 −0.2／自然饱和度 0.25／清晰度 0.4）＋质感项＋非零裁剪＋局部渐变；逐源记录于 `artifacts/c05-verification/t29/record.json`（原片摘要、确认/最终修订、imaging_id/plan_id、序号、裁后与映射回的源坐标）。

| 判据 | 普通图 | 真 RAW | 半透明夹具 |
| --- | --- | --- | --- |
| 100% 票据 vs 独立解码导出（含 alpha，最大通道差） | **0**（r1 跨源块界 x=512、r2 贴裁剪右缘） | **0**（r1 跨 x=1024、r2 贴裁剪右缘） | **0**（r2 覆盖三个 alpha 锚点） |
| 成片尺寸＝裁剪 | 2400×1600 ✓ | 3000×2000 ✓ | 320×192 ✓ |
| imaging_id 跨目标恒定 / plan_id 随目标变 | ✓ | ✓ | ✓ |
| 草稿不影响导出（活跃草稿下导出＝确认版字节） | ✓ | ✓ | — |
| 效果锚点非零差（零值版导出对照） | ✓ | ✓ | ✓ |
| 源变化导出拒绝 | —（真片只读） | — | ✓ `source_changed`（临时副本改写） |
| 精确 alpha | — | — | semi_anchor 32896/65535 → **128 精确**；A=0 恒零 |

存档落定：普通图 `Saved r182`、RAW `Saved r3`、夹具隔离存档——供 GUI 支路恢复。

## 2. 真 GUI 支路（核对相同有效状态与目标）

确认状态写入 GUI 存档根（`~/Library/Application Support/app.lumicraft.prototype/workspace`），GUI 应用**经文件对话框打开同一源** → 存档恢复同一确认状态（AX 逐值核对：普通图 r180 时段曝光 0.800/色温 0.300 ✓；RAW r3 曝光 0.500/色温 −0.200 ✓）→ 点「保存单项」导出 → 与服务导出比对：

| 源 | GUI 导出 | 与服务导出 |
| --- | --- | --- |
| 普通图（`lumicraft-r180.png`，现存 `t29/gui-ordinary.png`） | 5,109,834 B | **逐字节一致** |
| 真 RAW（`lumicraft-r3.png`，现存 `t29/gui-raw.png`） | — | **逐字节一致** |

不用截图、Canvas 回读或状态栏补像素；像素证据全部来自 GUI 导出文件与服务票据帧。

## 3. 过程记录（三处环境事故与修复，均非产品缺陷）

1. **GUI 存档库被残留故障触发器污染**：T25 `LUMICRAFT_VERIFY_FAULT=archive-write` 一轮留下的 `fault_block_update` 触发器（`BEFORE UPDATE … RAISE(ABORT,'injected')`）拦掉了本轮全部存档写入——已从真存档库删除该触发器；`inject_write_failure` 的建/删不闭环属测试基建缺口，已登记 T35 前复核。
2. **`open --env` 在本机不把环境变量传入新启动的 GUI 进程**（`launchctl setenv` 亦被沙箱拒）→ 放弃 AUTOOPEN，改走 t25 已验证的文件对话框流程。
3. **RAW 源的目录可达性**：文件面板默认落在上一张图的目录，type-select `_DSC3073.NEF` 被 JPEG 孪生 `_DSC3073.JPG` 前缀截胡 → 服务测试改为把同内容 NEF 副本放进 proto-photos 并对该路径提交确认状态（SHA-256 同为 `34d33177…f49972c5`），GUI 从同目录 type-select 必中；比对的临时改名操作已还原。

另：用户点拨「做不好可以请人肉眼看」——本任务最终未需要人工验收（字节比对是客观判据），该原则已写入长期记忆。

## 4. 生产代码改动（两处诊断输出）

- `save.rs` 写线程失败时 eprintln 存档错误详情（此前完全静默，SaveState 只有 stable code）；
- `archive.rs` update/insert/commit 失败点 eprintln SQLite 错误（同因）。
不改变任何行为与像素；`./scripts/check.sh` 全绿（`artifacts/c05-verification/t29-gate.log`）。

## 5. 边界

- 「源变化与同名／别名拒绝」的旧对话框/别名交错全量取证在 T30（B08 该句的对话框面）。
- Fit 与独立浮点面积参考由 T12/T14/T27/T28 已有证据覆盖，本任务未重复。
- GUI 支路使用的 Release 构建为 T25 产物（11:28 build，`lumicraft-desktop-proto`）；T35 最终构建复验将重建后复跑本文件命令。
