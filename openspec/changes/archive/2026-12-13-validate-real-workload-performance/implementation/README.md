# C23 · 实施索引与状态

> 本页是实施期的实时状态，不替代 `tasks.md` 勾选或 `openspec/specs/` 验收。结论只写已取证的部分；未测、受阻照实记。

## 阶段与任务状态（截至 2026-12-13 收尾，阶段 A 完成）

| 任务 | 状态 | 说明 |
| --- | --- | --- |
| T01 确认工程设备并冻结协议 | **确认完成 / 静态部分就绪** | 用户 2026-12-13 确认工程基准=本机 M5 Pro，发布覆盖暂单列留空。环境身份、样片哈希、C04 可比性已核（见 [01](01-protocol-freeze.md)）。 |
| T02 接只观测测量链 | **完成（RSS 已解阻）** | JS 绝对端点（FIX02）+ 滑杆 target（含镜头强度 change）+ 逐项绝对时钟事件（claim/published/failed）+ C12 端点；短轨迹 12/12、批导接线测试通过。逐进程 RSS 在当前宿主解阻：`ps` 可用，WebContent 按「启动窗 + 唯一性」归属（[02](02-measurement-chain-gaps.md)），EV 与混合串均采到峰值/尾段。 |
| T03 采基线并定位 Q-009 | **完成（含两处产品回归修复）** | Q-009 定位并修复（6→0，[03](03-q009-localization.md)）；修复后 EV 四格重采全 5/5、拒绝 0（[04](04-ev-baseline.md)）。24MP 散景 `bokeh-chain-1/2/3`：188.8/431.9/256.0 s，均带散景；散景 Fit 拖动 p95 **2833 ms**（5/5）；100% 因 CPU 帧期限隔离不可得。混合串 4/4 票据 + 两份成片读回（散景批项 477.8 s；风格 vs 已切方案 max 59）。期间修复：覆盖层人物绘制回归、方案指针未初始化（`archive.variant_missing`）、镜头强度 target 端点。 |
| T04 锁门槛并交接 C33 | **门槛表 v1.1 成稿 / C23-01 按 D4 不签过** | [05](05-threshold-table.md) v1.1：冷开、EV 四格、24MP 三轮、散景 Fit p95、RSS、混合并发全部锁定工程参考；**仅散景 100% 行缺证**（CPU 帧期限隔离），作为 C33 Metal 必验；B11 阶段 B。交接见 [07](07-phase-a-handoff.md)，C33 T04 闸门满足。 |
| T05（Q-009 修复） | **已修复，真机 2 轮复核通过** | 第一次「让位+重试」证伪回退（6→40）；第二次改「限显影缓存驻留至 Work 1/3（小额度保护）」（[03](03-q009-localization.md)）。真机同轨迹 2 轮：预算拒绝 6→**0**、peakWork 99.9%→**42.6%**、缓存驻留 3 张→**1 张**、19 帧正常无 error。254 测试+全门禁绿。只动驻留上限，未调额度/精度/显影；开发机参考不锁发布门槛。 |
| T06 其余取舍 | **Q-009 方向 A 已实施验证 / 方向 B 未实施** | 方向 A（限显影缓存驻留）已实施并真机 2 轮验证（见 T05）；方向 B（EV 移出 develop_key）触显影语义、波及 C33 容差，不实施（[06](06-t06-tradeoff.md)）。 |
| T07–T12 阶段 B | **完成并归档（T10 保留 B11 阻塞组未勾）** | 2026-12-14 两轮共采 + 冷机确认轮：旧候选 `4622ab56…` 发现并定位逐帧回执开销，**修复 `5d0f138` 后最终候选 `adaa8f72…`** 全腿复采（干净窗口，用户收起 Qoder）。冷开/24MP/手势/混合结构通过；**EV raw-100 维持未通过（用户 2026-12-14 决定接受）**——确认轮 229/269/234/219/215，单轮尖峰 269>246，其余三格达标（raw Fit 343、普通 100% 370、普通 Fit 416）；混合 RSS v1.2 按**有效轮语义判过**（47.11% 轮；66.03% 失败轮与历史轮 54.62% 全登记）；B11 点调色/全质感组保持阻塞、发布覆盖维持未定；C33-03 签收（附波动带边界）。见 [08](08-phase-b.md)、[11](11-ev-cold-confirm.md)、[HANDOFF](../HANDOFF.md)。 |

## 已确认口径（用户 2026-12-13）

1. **工程基准 = 本机 M5 Pro**（`Mac17,9` / Apple M5 Pro / 24 GB / macOS 27.2.1）。T01 前置满足，可在本机采基线与锁工程门槛。本机实测只对所测配置有效，**不定义首版支持下限**。
2. **发布覆盖暂不定**：最低机型与 macOS 单列留空，工程基准不自动成为发布下限。若最终发布覆盖与工程基准不同，只补无法复用的必要场景；发布覆盖未定或缺证不影响工程基线、定位与优化，也不冒充首版放行。

## 尚未满足的前置

- **C33 默认 Metal 候选已构建**：本页阶段 A 仍是 CPU 基线。阶段 B 不由工程候选的部分成功代签，见[C33 共采记录](../../2026-12-13-accelerate-lens-blur-with-metal/implementation/05-t08-execution-receipts.md)。

## 产物与证据分工

- 本目录：状态、判据→结论→证据路径的摘要，只记结果与口径。
- `artifacts/c23-verification/`：原始日志、trace、逐轮数据、导出成片（真实输入在 `datasets/`，不在本目录）。
- 保留候选构建按 `artifacts/release-evidence/README.md` 登记身份与摘要。

## 已完成的分析产物

- [01-protocol-freeze.md](01-protocol-freeze.md) — 环境身份、样片清单与哈希、C04/B11 可比性、固定协议参数。
- [02-measurement-chain-gaps.md](02-measurement-chain-gaps.md) — 生产测量链现有端点与需补的绝对时间/发布票据缺口。
- [03-q009-localization.md](03-q009-localization.md) — Q-009 预算拒绝的代码路径定位、已实施的申请点接缝与实机定位结论。
- [04-ev-baseline.md](04-ev-baseline.md) — T03 EV 四格基线、计时口径修正、确认帧缺口与 24MP 跨构建复用反例。
- [05-threshold-table.md](05-threshold-table.md) — T04 工程门槛表 v1.1（已测组锁值；仅散景 100% 行缺证，C23-01 不签过）。
- [06-t06-tradeoff.md](06-t06-tradeoff.md) — T06 Q-009 候选修复方向取舍（A 已实施验证／B 触语义未实施）。
- [07-phase-a-handoff.md](07-phase-a-handoff.md) — 阶段 A 交接：判据→结论→证据路径、已冻结给 C33 的协议/口径/身份、受阻根因。C23-01 按 D4 不签过。
- [08-phase-b.md](08-phase-b.md) — 阶段 B 实施记录：RSS 已知限制决策、T07 最终候选冻结、环境能力边界、复用矩阵与 T08–T12 状态。
- [09-frontstage-runbook.md](09-frontstage-runbook.md) — 阶段 B 前台执行清单：真机计分腿逐条命令、身份核对与收口步骤。
- [10-threshold-v1.2.md](10-threshold-v1.2.md) — 混合串 RSS 尾值单行修订（≤65%）与有效轮判定语义（用户 2026-12-14 批准）。
- [11-ev-cold-confirm.md](11-ev-cold-confirm.md) — 决策 1 的 EV 四格冷机确认轮：前置、命令与预登记判定规则（待跑后回填）。

## 本轮源码改动（已提交 `671ef00`）

- **T03 发现并修复的两处产品回归**（详见 [03](03-q009-localization.md)）：
  - `apps/desktop/src/overlay_renderer.js` + `production.js`：`drawPersonCandidates` 移入渲染器（用 view 快照）、补回 `overlayPoint` —— 修复 12-11 重构引入的跨模块自由变量（人物检测一画候选就抛错）。
  - `crates/lumicraft-service/src/archive/variants.rs`：`save_exact_variant_in` 首建默认方案时初始化 `photo_source.current_variant_id`（否则只经镜头/蒙版/形变编辑的照片在整组批导里报 `archive.variant_missing` 被排除）；回归测试 `c21_lens_archive.rs::first_lens_save_initializes_current_variant_pointer`。
  - `apps/desktop/src/lens_controller.js` + `production.js`：镜头强度滑杆 `change` 补只观测 `fix02("target")` 端点（D3 口径）。
- `crates/lumicraft-service/src/lib.rs`：`work_reject_detail`、`EditorService::emit_work_reject`，`working_for_with` 两处 Work 申请失败时记 `work.reject`（站点／请求字节／在用／上限／稳定码）。
- `crates/lumicraft-service/src/tests.rs`：2 项确定性测试（`c23_work_reject_detail_is_controlled`、`c23_develop_work_image_reject_records_site`）。
- `apps/desktop/src-tauri/src/production.rs`：门控 `LUMICRAFT_C23_TRACE=1` 下 `prod_diagnostics` 带出有界 `c23RejectSites`，随快照落 `production.jsonl`；默认关闭、不改成像。
- Work 拒绝探针覆盖 `develop.work_image` / `develop.samples` / `execute.fit` / `execute.tiles` / `execute.warp_tile` / `execute.block`，全部失败路径零开销 emit。
- **Q-009 修复**（`lib.rs`）：显影缓存驻留上限从 Work 全额收至 `max_work/3`（<512MB 全额保护），只动驻留、不动 develop_key/显影/精度/额度；`cache.rs` 加 2 项 Q-009 确定性测试（复现 + 限缓存后执行块成功）。真机 2 轮复核见 [03](03-q009-localization.md)。

## 构建与真机取证（本机 M5 Pro 参考）

- 门控 Release：git `9b48e3a`（含未提交源码改动），基线 bin SHA-256 `36930ee8c1893e4219b86408e2450aa519c67f28c2ed83b6bc17664ac5a4f44e`（build5.log，含逐项事件日志 + `fix02("target")` + 松手不误配 intent）；**Q-009 修复后构建 `1e9e223f4deffdba09c35279267f6efd4f1c2abdb4642872a382f0d4c5f1372b`**（build-t05a.log，限显影缓存驻留 1/3）。中间构建：定位轮 `dc515b4b…`、逐项接线 `31c92172…`、证伪轮 `8828c574…`。修复后测量链：`e0930938…`（导出目录提示）→ `811cd3b3…`（覆盖层修复，fix2）→ `22956eaf…`（镜头强度端点）→ `91992c20…`（方案指针初始化，fix4，混合串 4/4）；完整身份链见 [05](05-threshold-table.md) 首行。
- 短轨迹：`artifacts/c23-verification/short-trace/result.json`（12/12，Fit、冷开、EV 拖动、IPC/事件配对、隐私）。
- Q-009 复现：`artifacts/c23-verification/short-trace/q009/result.json`（8/8，100% 48 槽 EV，6 次拒绝定位 `execute.block`）；修复后 `q009-fixcheck/`、`q009-fixcheck-2/result.json`（2 轮拒绝均 0、peakWork 42.6%、缓存 1 张、19 帧正常）。
- EV 无导出四格基线：`artifacts/c23-verification/short-trace/baseline/{raw,ordinary}-{100,60}/summary.json`（各 5 轮，统一毫秒单位与 2s 确认窗；raw-100 仅 2/5 有效、其余 5/5；见 [04](04-ev-baseline.md)）。开发机参考，不锁门槛。
- 24MP 单项：`baseline/bokeh-1/` 为 C21 旧档跨构建冷开的反例（成片=未散景，作废）；`bokeh-tools/` + `c23_bokeh_chain.py` 在当前构建重走完整链，三轮均有效：188.8 / 431.9 / 256.0 s，成片 maxdiff=188（确带散景）。v1.1 按逐次与最大值锁工程参考，不以一致性作废。
- 逐进程 RSS：已解阻。EV 轨迹 App 峰值 1.41 GiB、尾段不增长；混合串 App 峰值 3.45 GiB、尾值 1.61 GiB；见 `short-trace/resources/summary.json`、`mixed-full/rss.json`，归属规则见 [02](02-measurement-chain-gaps.md)。
- 驱动脚本 `short-trace/*.py`（本机产物，不入库）；日志副本在各自 `logs/`。

## 阶段 A 收口（T01–T06）

- **数据做齐，C23-01 按 D4 不签过**：唯一缺证是散景 100% 拖动——CPU 全分辨率帧 `renderUs≈149.75 s` 超帧应答期限，产品按设计隔离实例，不允许绕过帧期限取证；已测组与混合串判据全部锁入[门槛表 v1.1](05-threshold-table.md)，C33 的 T04 闸门已满足。
- 已测：冷开 6/6、EV 四格修复后全 5/5（拒绝 0）、24MP 散景三轮原尺寸 PNG、散景 Fit p95 2833 ms、逐进程 RSS、混合串 4/4＋两份成片读回。B11 同口径留阶段 B（T10）。
- Q-009（T05）已修复并真机 2 轮复核（预算拒绝 6→0，[03](03-q009-localization.md)）；方向 B（EV 移出 develop_key）未实施（[06](06-t06-tradeoff.md)）。
- 逐项判据→结论→证据路径、为 C33 冻结的协议／计时／身份、受阻根因见 [07-phase-a-handoff.md](07-phase-a-handoff.md)。
- T07–T12：C33 默认 Metal 实现已归档交接；阶段 B 在最终候选补 100% 与 B11 同口径、与 CPU 基线对照，并共采 [v1.2](10-threshold-v1.2.md) 混合串。

## 门控观测接缝（默认关闭，已在混合串使用）

- `prod_boot_hint.c23ExportDir`（`production.rs`）与 `export_controller.js` 的目录提示分支：env 未设置时走原生面板。mixed-full 在 fix4 上经 `LUMICRAFT_C23_EXPORT_DIR` 跑通 4/4 claim+published 与两份成片读回（`artifacts/c23-verification/short-trace/mixed-full/`），据此端到端验证；仍是只观测门控接缝，默认关闭、不改成像，阶段 B 继续同口径使用。

## 阶段 B 收口结论（2026-12-14 19:35，最终候选 `adaa8f72…`，`5d0f138`）

- **定位并修复（本 change 内）**：旧候选 EV 超锁的成分为 C33 T08 逐帧回执（无镜头预览每次请求/交付的 JSON+日志，Release 上约 3–4 ms/帧；trace-off A/B 回到 fix2 渲染水平）。修复：`preview_flow.rs` 仅在有镜头附件时构建 `lens_trace`；测试契约同步；门禁 `check-b-evfix.log` all gates ok。
- **C23-01**：维持按 D4 不签过（阶段 A 100% CPU 缺证；不改判）。
- **C23-02**：**未通过**。冷开（3377≤3650 / 3279≤3415）与混合项目结构判据全部通过；EV 普通两格通过（372≤376、423≤430），RAW 两格 p95 超锁（294/340 > 246、538/547 > 532），失败轮均为「松手落在在途渲染」的慢模式（快模式 233/253、359/363 不超）；混合 RSS v1.2 尾比最终候选 66.03%（败）与 47.11%（过）两轮均有效、旧候选 54.62%（过），65% 线位于平台解码器尾值波动带内。
- **C23-03**：24MP 三轮 16.3 s/maxdiff 188/Metal 回执、Fit p95 821、100% 5/5 无隔离 691、混合结构每轮全过。
- **C23-03**：**通过**。三轮 24MP 原尺寸 PNG 16.1 s（≤431.9 s）、maxdiff 188、Metal 回执同票据（4.72–4.75 s）；Fit p95 803（≤2833）、100% 5/5 无隔离 p95 683；混合串 A 项 Metal 实发 + 三类同窗。
- **B11（适用范围）**：共通 EV 四组按 C05 相对式（对 C04 p95）全部达标、冷开 5 次/源补齐；点调色/全质感为 C05-only 组，无同候选驱动，保留阻塞，不代签全部 B11（C05 历史亦未签收）。
- **门禁**：复用 `check-b-final.log`（all gates ok，`c33_*` 全绿），此后产品源码零改动。
- **边界**：工程结果仅对所测 M5 Pro 配置有效；发布覆盖未定；不代签 C24。EV 超限项交用户决定是否立项定向修复，门槛原值不改。
- 原始证据：`artifacts/c23-verification/short-trace/baseline/{cold-open-v12b,cold-open-b11,raw-100-v12c,raw-60-v12d,ordinary-100-v12b,ordinary-60-v12b}/`（C23）；`artifacts/c33-verification/short-trace/{baseline/bokeh-chain-4..6,baseline/bokeh-gesture-v12b,a-quality-near-final,b-window-final,jpeg-fixture-final2,mixed-c23b-v12-20261214-184857}/`（C33 共用）；日志副本 `artifacts/c23-verification/frontstage/`。
