# 07 · C23 阶段 A 交接（T01–T06 → C33 / 阶段 B）

日期：2026-12-13。工程基准（用户确认）：本机 `Mac17,9` / Apple M5 Pro / 24 GB / macOS 27.2.1。
**本交接只对所测配置有效，不定义首版支持下限**；发布覆盖（最低机型／macOS）单列留空，不推断。

## 签署状态

- **阶段 A 数据做齐，但 C23-01 按 D4 不签过**：散景 **100%** 拖动行在 CPU 上不可得（全分辨率帧 `renderUs≈149.75 s`，超帧应答期限，产品按设计隔离实例）。其余全部判据已取齐并可复核。
- C33 的 T04 闸门已满足：可据本页与[门槛表 v1.1](05-threshold-table.md)进入默认 Metal 实现；阶段 B（T07–T12）在最终候选上补 100% 与 B11 同口径，并与本页 CPU 基线对照。

## 判据 → 结论 → 证据路径

| C23-01 判据 | 结论 | 证据路径 |
| --- | --- | --- |
| 可重放环境／构建／输入配方／输出／事件证据 | ✅ 环境、样片 SHA、配方、轮次、构建链固定；事件链可复算 | [01](01-protocol-freeze.md)、[README](README.md) |
| 冷开 RAW／普通图（3 轮） | ✅ RAW max 3650 ms、普通图 max 3415 ms，6/6 有效 | `short-trace/baseline/cold-open/summary.json` |
| Fit／100% EV 拖动（修复后重采） | ✅ 四格全 5/5：raw Fit 532 / raw 100% 246 / ord Fit 430 / ord 100% 376 ms（p95）；预算拒绝全 0 | `baseline/{raw,ordinary}-{60,100}-fix2/summary.json` |
| 24MP 散景 CPU 单项（原尺寸 PNG） | ✅ 三轮有效：188.8 / 431.9 / 256.0 s；maxdiff 188 | `baseline/bokeh-chain-{1,2,3}/` |
| 散景 Fit 拖动确认 p95 | ✅ 5/5：p95 2833 ms（2818–2833） | `baseline/bokeh-gesture/salvage.json` |
| 散景 100% 拖动确认 p95 | ❌ **CPU 不可得**：`frame_quarantine`（render 149.75 s / response 177.96 s）；交 C33 Metal 必验 | `bokeh-gesture/salvaged-*.jsonl`、[04](04-ev-baseline.md) |
| 逐进程 RSS | ✅ App 拖拽峰值 1.41 GiB、10 s 尾段不增长；WebContent ~93 MiB（唯一性归属） | `short-trace/resources/summary.json` |
| 混合串（大 TIFF 局部＋双方案＋Film 复合风格＋24MP 散景批项＋未缓存人物分析） | ✅ 4/4 claim+published、0 失败；散景批项 477.8 s、其余 4.6–21.5 s；D1–D3 快照均「散景项已领取未发布 + analysis/delivery/interactive 三类准入并存」；两份成片读回（bokeh vs 未散景 max 164；风格 vs 未风格 max 45；风格 vs 已切 B 方案 max 59 / mean 13.94） | `mixed-full/evidence.json`、`mixed-full/target/` |
| 混合串进程 RSS | ✅ App 峰值 3.45 GiB、尾值 1.61 GiB；账本 `dropped=0`、`gapSinceBoot=false`、等待链完整 | `mixed-full/rss.json`、`evidence.json` |
| 门槛表绑定实测配置、可重放给 C33 | ✅ v1.1（仅 100% 散景行缺证） | [05](05-threshold-table.md) |
| B11 同口径对照 | ⏭ 阶段 B（T10），不在本段签 | [05](05-threshold-table.md) 对应行 |

## T03/T05/T06 期间修复的产品缺陷（均带证据）

1. **覆盖层回归**（`811cd3b3…`）：重构后 `drawPersonCandidates`／`overlayPoint` 成跨模块自由变量，人物检测一画候选即抛错并被当作失败；已把绘制移入 `overlay_renderer.js` 并补回 `overlayPoint`。干净会话「局部→人物→检测人物」2.4 s 出「唯一人物覆盖」。C32 归档候选早于该重构，故历史证据未暴露。
2. **方案指针未初始化**（fix4 `91992c20…`）：`save_exact_variant_in` 为无档照片首建默认方案（镜头/蒙版/形变共用）时未初始化 `photo_source.current_variant_id`，整组批导把该照片判 `archive.variant_missing` 排除。已补同款懒初始化；回归测试 `c21_lens_archive.rs::first_lens_save_initializes_current_variant_pointer`（该文件 5/5）。
3. **镜头强度观测端点**（`22956eaf…`）：滑杆只在 `change` 提交且无 target 端点；补 `fix02("target", {label:"虚化强度"})`，散景 p95 才可配对。

## 为 C33／阶段 B 冻结、可直接重跑的部分

- 协议与计时口径、24MP 输入身份、成片有效性判据、构建身份链：见[门槛表 v1.1](05-threshold-table.md)。
- 混合串驱动与证据链：`short-trace/c23_mixed_full.py`（fix4 上 4/4 通过）、`c23_mixed_verify.py`；B 参考导出用 `c23_single_export.py` 复用混合 HOME（当前=B 方案）。
- 100% 散景的必验路径：C33 Metal 候选须在 100% 下 5/5 出确认帧且**不触发 `frame_quarantine`**，并报告 p95。

## 受阻根因（如实留给阶段 B／C33）

1. **散景 100%（CPU）**：帧期限保护按设计隔离；不是脚本或驱动缺陷，也不允许绕过帧期限取证。
2. **B11 同口径**：C04 旧档 `fa1e05c` + 不同探针，需 T10 逐组判定复用或补缺。

## 门禁与源码状态

- 源码改动：`production.rs`（C23 探针+fix02 target 白名单）、`export_controller.js`（目录提示）、`production.js`（target 端点+overlay 接线+fix02 透传）、`overlay_renderer.js`（人物候选绘制）、`lens_controller.js`（强度 target 端点）、`lib.rs`/`cache.rs`（Q-009）、`batch_export/drive.rs`+`c23_observe.rs`（逐项票据）、`archive/variants.rs`（方案指针）+ 回归测试。
- 本轮门禁与提交见 [README](README.md)「本轮源码改动」与 git 记录；未推送。
