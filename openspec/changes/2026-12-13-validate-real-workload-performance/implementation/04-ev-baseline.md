# 04 · T03 EV 基线取证与确认帧缺口（开发机参考，不锁门槛）

日期：2026-12-13。EV 四格与 24MP 单项基线采于构建 git `9b48e3a` + 未提交探针源码，bin SHA `36930ee8c1893e4219b86408e2450aa519c67f28c2ed83b6bc17664ac5a4f44e`（修复前）。Q-009 后续在 `1e9e223f…` 修复（限缓存驻留，03），修复后于 `811cd3b3…` 按同轨迹重采四格（见下文）；本页修复前数值只作对照。本机 M5 Pro 工程基准；不锁发布门槛。

## 新增的只观测端点

- `fix02("target", {intent, label, value})`（`apps/desktop/src/production.js` 的 `bindSlider` 输入处理）：滑杆原始末输入的目标值，绝对 JS 钟 `t`（FIX02 中央助手统一打点），按活动 `state.gesture.intent` 配对。
  - 只在手势在期内发：松手后到下一手势 begin 前的 re-zero 输入若不发，会被回退的 `state.intent` 误配到上一轮，破坏 D3 按票配对。
  - Rust 白名单新增 `target` 事件码（`production.rs::prod_fix02_trace`）。
- 这条端点补上 D3「末有效输入 → 同确认修订 `putImageData`」的**输入端**，不拿 `draw` 上报或候选帧代替。

## 计时口径修正（2026-12-13）

- FIX02 绝对钟 `t` 的单位是**微秒**（`performance.now()*1000`）。早版把 `t` 差直接标成 `_ms`，量级错 1000×；已按 `/1000` 统一换算为毫秒。
- 确认帧配对窗口：**commit 后 2 秒内的首条 confirmed-phase draw**。窗口前用「commit 之后第一条 confirmed」会把下一轮的确认帧（落在 5.5 s 后）错配进本轮，制造假 p95。窗口与单位修正后对已采日志重算（`analyze()`），不重跑 GUI，保持证据一致。
- 这两处是分析口径修复，不是产品改动；不调阈值、不改配对对象语义。

## EV 无导出基线四格（`baseline/{raw,ordinary}-{100,60}/`）

统一轨迹：5 轮 × 48 槽非夹限 EV 三角波（−0.6…+0.6，4 s/轮），末槽松手 + 确认；端点=末 `target`（绝对 JS 钟）→ commit 后 2 s 内首条 confirmed `draw`（同一 JS 钟）。数据只作开发机参考。

| 组 | 源片 | 视图 | 有效轮 | p50 | p95 | max | 判定 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| raw-100 | `_DSC3073.NEF` | 100% | 2/5 | 235 ms | 286 ms | 286 ms | partial：3 轮确认帧缺，按 D3 记失败、不补数 |
| raw-60 | `_DSC3073.NEF` | Fit | 5/5 | 521 ms | 538 ms | 538 ms | 完整（5 轮 p95=max） |
| ordinary-100 | `DSC_0055.JPG` | 100% | 5/5 | 333 ms | 368 ms | 368 ms | 完整 |
| ordinary-60 | `DSC_0055.JPG` | Fit | 5/5 | 426 ms | 427 ms | 427 ms | 完整 |

- 每组 `summary.json` 含逐轮 `latency_ms`、`missingConfirmedFrameRounds`、`minDistinctCandidates`（本轮实际绘制的不同候选帧数，raw 100 组 ≥ 11、ordinary 100 组 ≥ 11）、单位说明与窗口。
- RAW 100% 确认帧 3/5 缺是产品行为（`requestPreviewFinal` 的终帧在连续拖动下被下一轮 `gesture begin` 抢先），不是分析凑数；与 Q-009 的 `execute.block` 拒绝同一轨迹口径，互为佐证。

## 24MP CPU 散景单项（轮 1–2 首批取证）

### 关键发现：C21 旧档不能跨构建冷开复用（D2 可比性）

- 直接冷开 C21 final4 已确认深度的隔离档（lens `focus=(0.548,0.668)`、`focus_depth=0.691`、`strength=82`，depth `source_hex=a1017da5…`=picture1.jpg、develop_key `68728dd7…`）后走正式导出：
  - 出片墙钟仅 `export_batch.ms=4114`、成片 22.06 MB；用 PIL 逐通道对比发现**与未散景基线零差（maxdiff=0），与 C21-lens 差 821 万像素** → lens 段根本没执行。
  - 根因：C21 档 schema 13、`versions.engine` 为空；C23 当前构建的 `imaging_engine()` 已并入 `MAKEUP_ENGINE_VERSION`（C17）等，`snapshot.develop_key()` 随之变化。`recipe.rs` 的 `binding.reference().develop_key != snapshot.develop_key()` 判失效、丢弃 lens 绑定。这是跨构建证据不可复用的实证，**不是** 24MP 散景的真实墙钟，作废该轮（见 `baseline/bokeh-1/`，保留作反例）。
- 结论：24MP 单项必须在**当前构建**上重走完整正式链（估计深度→应用焦点→冷开→改强度→出片），depth develop_key 才会与当前成像身份匹配。已在 `bokeh-tools/` 用 C23 门控 app 跑该链。

### 重走链实测（当前构建，`c23_bokeh_chain.py`）

- 在当前构建用正式入口重新估计深度→应用焦点→强度 82→当前 1 张原尺寸 PNG，每轮独立隔离 HOME。
- 轮 1（`baseline/bokeh-chain-1/result.json`，7/7）：新 depth `object_id=depth-18f0cd94e7826420-1`、强度 82；成片 PIL 对照未散景基线 maxdiff=188（**确带散景**，与旧档反例 maxdiff=0 相反）；GUI 墙钟 188.8 s、`export_batch.ms=178654`；成片 19.84 MB。
- 轮 2（日志 7/7，用户叫停前未写 result.json）：GUI 墙钟 431.9 s、成片 19.84 MB、maxdiff=188；`export_batch.ms` 未落盘，不引用。
- 轮 3（首启）：完成到强度确认即被叫停，无墙钟；随后按同链补齐并在下文单独入表。
- **离散很大（188.8 s vs 431.9 s）**；v1.1 补第 3 轮后不要求三轮一致，改按逐次与最大值锁工程参考（见下文与 [05](05-threshold-table.md)）。焦点落点 `(0.436,0.644)`、`focus_depth=0.0069`（与 C21 的 `(0.55,0.66)` 不同，因窗口 resize/坐标映射差异），记入结果；墙钟基线仍有效（成因片带散景、同强度 82），但 C33 对照须用同一落点口径。
- 源片 `datasets/person-samples/picture1.jpg`（sha `a1017da5…`，4020×6028≈24.2MP）；单项与并发批项不可混比（D2）；C33 Metal 前 CPU 对照。
- 用户叫停后不再启动 GUI；后续补轮需重新授权。

## 修复后 EV 四格重采（fix2，构建 `811cd3b3…`）

Q-009 修复（限显影缓存驻留）后，按同一 48 槽轨迹在修复构建上重采四格（隔离 HOME，各 5 轮；每轮结束按「诊断」取 `budget.rejects` 与 `c23RejectSites`）。证据 `baseline/{raw,ordinary}-{100,60}-fix2/summary.json`。

| 组 | 有效轮 | p50 | p95 | max | 预算拒绝 | 有效候选帧（最少） |
| --- | --- | --- | --- | --- | --- | --- |
| raw-100 | 5/5 | 245 ms | 246 ms | 246 ms | 0 | 16 |
| raw-60（Fit） | 5/5 | 528 ms | 532 ms | 532 ms | 0 | 10 |
| ordinary-100 | 5/5 | 371 ms | 376 ms | 376 ms | 0 | 11 |
| ordinary-60（Fit） | 5/5 | 423 ms | 430 ms | 430 ms | 0 | 9 |

- 修复前 raw-100 只有 2/5 有效（3 轮确认帧缺）；修复后 5/5，确认帧稀疏与拒绝同源消失。
- 四格均零预算拒绝；与修复前参考值（raw-100 235/286、raw-60 521/538、ord-100 333/368、ord-60 426/427）量级一致，未见过优化后回填。
- 旧构建（`36930ee8…`）四格保留作修复前对照，不混算。

## 24MP 散景第 3 轮（构建 `811cd3b3…`）

| 轮 | GUI 墙钟 | `export_batch.ms` | 成片 | PIL maxdiff | 备注 |
| --- | --- | --- | --- | --- | --- |
| 1 | 188.8 s | 178654 ms | 19.84 MB | 188 | `bokeh-chain-1/result.json` |
| 2 | 431.9 s | 未落盘 | 19.84 MB | 188 | 用户叫停于写 result 前（日志 7/7） |
| 3 | 256.0 s | 244464 ms | 19.84 MB | 188 | `bokeh-chain-3/result.json`（焦点 `(0.4357,0.6443)`、depth 0.0069、强度 82） |

三轮均为有效轮（成片经 PIL 对照带散景）；离散 188.8–431.9 s，按 D1 报告逐次与最大值、不以一致性作为作废条件，也不把慢 CPU 墙钟当产品目标。

## 散景 Fit／100% 强度拖动确认（构建 `22956eaf…`）

- **Fit**：5 轮「拖到 ~80–82% 松手 → 确认帧」全部有效；末有效输入（滑杆 `change` 的 `target`）→ 其后首条 confirmed draw：2818 / 2821 / 2833 / 2826 / 2829 ms，**p50 2826 / p95 2833 / max 2833**；`c12-preview` 显示 Fit 散景帧 `renderUs≈2.82 s/帧`（帧 1035×1552）。
- **100%**：进入 100% 后首个散景帧 `renderUs=149,750,321`（≈149.75 s）、`responseUs=177,956,144`（≈177.96 s），超过前端帧应答期限；`production.jsonl` 记 `frame_quarantine{already:false,outstanding:1}`，界面提示「帧传输未应答，本实例已隔离」（用户可见）。
- **结论**：CPU 路径下 100% + 已确认散景的交互**不可完成**（非脚本问题，是帧期限保护按设计隔离）；100% 计分轮不可得。证据 `baseline/bokeh-gesture/salvage.json` 与 `salvaged-*.jsonl`（该次运行被停止，Fit 组从原始日志复算，未写常规 summary）。
- **对门槛的含义**：Fit 行可锁工程参考（2833 ms）；100% 行无法在优化前用 CPU 数据锁定，按 D4「工程基准本身缺依据的门槛不签过」保留缺证，并作为 C33 Metal 的必验路径——Metal 候选须 100% 五轮无隔离出帧并报告 p95。


- **确认帧 logging（已解决）**：`requestPreviewFinal()` 在连续拖动下仍会合并迟到 draw；本轮已改用 FIX02 滑杆 `target` 端点＋commit 后 2 s 窗配对，修复后四格全 5/5（见上）。C04 的 `c05paint` 探针挂旧构建 `fa1e05c`，未复用。
- **逐进程 RSS（已解阻）**：夜间宿主 `ps` 可用，按 [02](02-measurement-chain-gaps.md) 归属规则采到峰值与尾段；`resources/summary.json`、`mixed-full/rss.json`。
- **已补／留阶段 B**：24MP 第 3 轮已补（256.0 s，见上）；混合串已跑（4/4，见 [07](07-phase-a-handoff.md)）；B11 全组按 T10 在阶段 B 逐组判复用或补缺。
- 本页所有数字是开发机参考，**不冻结门槛、不定义发布支持下限、不冒充通过**。
