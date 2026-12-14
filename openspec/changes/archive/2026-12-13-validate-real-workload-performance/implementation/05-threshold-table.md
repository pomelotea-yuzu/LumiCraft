# 05 · T04 版本化工程门槛表 v1.1（阶段 A，交 C33）

> 本页保留 v1.1 历史锁表。阶段 B 新轮只将混合串 App RSS 尾值更新至 [v1.2](10-threshold-v1.2.md)，其余仍用本表。

日期：2026-12-13。工程基准（用户确认）：本机 `Mac17,9` / Apple M5 Pro / 24 GB / macOS 27.2.1。
**本表只对所测配置有效，不定义首版支持下限**；发布覆盖暂单列留空。
测量构建链（同工作树，接缝默认关闭、不改成像）：`36930ee8…`（基线）→ `1e9e223f…`（Q-009）→ `e0930938…`（导出目录提示）→ `811cd3b3…`（覆盖层回归修复）→ `22956eaf…`（镜头强度 target 端点）→ `91992c20…`（方案指针初始化修复，fix4）。各测试场景注明的构建即该行证据的构建。

## 状态（诚实口径）

- 已锁工程参考：冷开、EV 四格（修复后重采）、有效候选帧、24MP 原尺寸 PNG 三轮、散景 Fit 拖动 p95、逐进程 RSS、混合项目并发与两份成片读回。
- **缺证/不可得**：散景 **100%** 拖动（CPU 全分辨率帧 `renderUs≈149.75 s` 超帧应答期限，产品按设计隔离实例，见 [04](04-ev-baseline.md)）——按 D4「工程基准本身缺依据的门槛不签过」保留缺证，作为 C33 Metal 候选必验路径；B11 同口径为阶段 B（T10）。
- **C23-01 不签过**：因散景 100% 行无法在优化前锁定。其余行与混合串判据已取齐，C33 可据此推进默认 Metal 实现（T04 交接完成）。

## 门槛表 v1.1（工程门槛，非发布）

| 组 | 输入／配方 | 端点与判法 | 单位 | 本轮基线 | 锁定值（工程参考） | 依据 |
| --- | --- | --- | --- | --- | --- | --- |
| 冷开至首个可编辑帧 | RAW `_DSC3073.NEF` / 普通图 `DSC_0055.JPG`，各 3 轮，独立 HOME（`36930ee8…`） | 进程启动→FIX02 首个 draw；逐轮最大值 | ms | RAW [3596,3650,3490] max 3650；普通 [3382,3380,3415] max 3415；6/6 有效 | **max ≤ 3650 / ≤ 3415** | `baseline/cold-open/summary.json` |
| 无导出 EV · RAW Fit | 48 槽非夹限三角波 4 s × 5 轮（`811cd3b3…` fix2） | 末 target→commit 后 2 s 内首条 confirmed draw；最近秩 p95 | ms | p50 528 / p95 532 / max 532；5/5；bokeh 无 | **p95 ≤ 532** | `baseline/raw-60-fix2/summary.json` |
| 无导出 EV · RAW 100% | 同上（fix2） | 同上 | ms | p50 245 / p95 246 / max 246；**5/5**（修复前 2/5） | **p95 ≤ 246** | `baseline/raw-100-fix2/summary.json` |
| 无导出 EV · 普通图 Fit | 同上（fix2） | 同上 | ms | p50 423 / p95 430 / max 430；5/5 | **p95 ≤ 430** | `baseline/ordinary-60-fix2/summary.json` |
| 无导出 EV · 普通图 100% | 同上（fix2） | 同上 | ms | p50 371 / p95 376 / max 376；5/5 | **p95 ≤ 376** | `baseline/ordinary-100-fix2/summary.json` |
| 有效候选帧数（EV） | 四格 | 松手前不同有效候选 draw 数，逐轮最小 | 帧 | raw100 16 / raw60 10 / ord100 11 / ord60 9 | **≥ 9（Fit）/ ≥ 11（100%）** | 各 `summary.json`；B11 原下限 Fit 4 / 100% 2 |
| 预算拒绝（EV 轨迹） | 四格 | 每轮结束「诊断」取 `budget.rejects` 与 `c23RejectSites` | 次 | 四格全部 **0 / 0** | **0** | 同 summary；Q-009 修复后复核 |
| 24MP 散景原尺寸 PNG | `picture1.jpg` 24.2MP，正式链「估计深度→应用焦点→强度 82→当前 1 张 PNG」（`1e9e223f…`／`e0930938…`／`811cd3b3…`） | `export_batch.ms` + GUI 提交→PNG 稳定墙钟；PIL 对照带散景 | s / ms | 轮1 188.8 s / 178654 ms；轮2 431.9 s / 未落盘；轮3 256.0 s / 244464 ms；三轮 maxdiff 188 | **报告逐次与最大值，max ≤ 431.9 s（GUI 墙钟）**；不以一致性作废 | `baseline/bokeh-chain-{1,2,3}/` |
| 散景 Fit 拖动确认 p95 | 同 24MP，确认深度/焦点/强度 82（`22956eaf…`）；强度滑杆 change 提交 | 末 target→其后首条 confirmed draw；5 轮最近秩 | ms | 2818 / 2821 / 2833 / 2826 / 2829；p50 2826 / **p95 2833** / max 2833；5/5 | **p95 ≤ 2833** | `baseline/bokeh-gesture/salvage.json`（Fit 帧 renderUs≈2.82 s） |
| 散景 100% 拖动确认 p95 | 同上，100% 视图 | 同上 | ms | **CPU 不可得**：full100 帧 `renderUs=149750321`、`responseUs=177956144`，`frame_quarantine` 实例隔离 | **不锁（缺证）**；C33 Metal 候选必须 5/5 无隔离出帧并报告 p95 | `bokeh-gesture/salvaged-*.jsonl`、[04](04-ev-baseline.md) |
| 逐进程 RSS（EV 轨迹） | RAW 100% 12 槽拖动 + 排空 10 s（`811cd3b3…`） | 约 200 ms 采样 App 与归属 WebContent；峰值/结束/尾段 | KiB | App 1,478,672 / 1,324,928；尾段 1,324,928 / 1,323,792；WebContent 95,536 / 95,216 | **App 峰值 ≤ 1.45 GiB、尾段不增长（≤ 峰值）** | `short-trace/resources/summary.json`；归属规则见 [02](02-measurement-chain-gaps.md) |
| 混合项目并发（C23-02/03 待锁项） | 大 TIFF 局部＋双方案（批中另存 B 并切为当前）＋Film 复合风格＋24MP 散景批项＋未缓存人物分析（`91992c20…`） | 逐项 claim→published（Rust 单调钟）、发布间隔、三类准入交叠、两份成片独立读回 | ms / 像素 | 4/4 published、0 失败；散景项 **477.8 s**，普通图 21.5 s、人物 4.6 s、TIFF 7.8 s；发布间隔 [21473, 4637, 7789] ms；D1–D3 快照均「散景项已领取未发布 + 三类准入并存」；读数：bokeh vs 未散景 max 164；风格 vs 未风格 max 45；风格 vs 已切 B 方案 max 59 / mean 13.94 | **并发窗口须覆盖三类工作：散景批项 claim→published 期间，分析终端与局部手势均已完成且账本无缺段**；发布首项即该批散景项；两份成片同尺寸且效果见证 >0 | `mixed-full/evidence.json`、`mixed-full/target/` |
| 混合串进程 RSS | 同上 | 约 200 ms 采样至批终态后 10 s | KiB | App 峰值 3,612,384 / 尾值 1,690,288；WebContent 峰值 184,000 / 尾值 183,840；`dropped=0`、`gapSinceBoot=false` | **峰值 ≤ 3.5 GiB；尾值回落（≤ 峰值 1/2）** | `mixed-full/rss.json`、`evidence.json` |
| B11 同口径对照 | 原协议 48 槽 | T10 逐组判可复用或补缺 | — | 阶段 A 未做 | **阶段 B（T10）** | [01](01-protocol-freeze.md) §4 |

## 已为 C33 冻结、可直接复用的部分

- 协议：48 槽非夹限 EV 三角波、4 s/轮、5 轮、1600×1000 物理 DPR 2；冷开每轮独立 HOME。
- 计时口径：FIX02 绝对 JS 钟 `t`=µs；EV 确认帧窗 commit+2 s；散景强度滑杆以 `change` 的 `target` 为端点（fix 后端点）。
- 24MP 输入：`picture1.jpg` sha `a1017da5…`；深度每构建正式入口重估（当前链 focus `(0.4357,0.6443)`/depth 0.0069/强度 82；手势组 focus `(0.5235,0.5874)`/depth 0.5986/强度 83，按组记录）；成片有效性以 PIL 对照未散景 maxdiff>0 判定。
- 构建身份：见本页首行链；fix4=`91992c204322b86018901e8139986b6661b1a82eed5319a4f0297d5b6e6869dd`。
- 已验证的产品修复（对 C33 实现有直接关系）：覆盖层人物候选绘制回归、镜头/对象首存方案指针、镜头强度 target 端点，见 [03](03-q009-localization.md)。

## 版本与升级条件

- v1.0：已采组锁参考值；多组缺证。
- **v1.1（本版）**：EV 四格修复后重采（全 5/5、拒绝 0）、24MP 三轮齐、散景 Fit p95 锁定、RSS 解阻、混合串 4/4 与两份读回成证据。**散景 100% 因 CPU 帧期限隔离不可得**——C23-01 不签过；C33 可推进。
- v2.0 条件：阶段 B 在 Metal 候选上补 100% 与 B11 同口径；修改须先说明影响并经授权。
- 本表不因阶段 A 完成而归档 C23。
