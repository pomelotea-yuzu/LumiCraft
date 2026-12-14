# 08 · 阶段 B 实施记录（T07–T12，已收口）

日期：2026-12-14。工程基准：本机 `Mac17,9` / Apple M5 Pro / 24 GB / macOS 27.2.1。
**本页只对所测配置有效，不定义首版支持下限**；发布覆盖（最低机型／macOS）单列留空。

## 前置决策（用户 2026-12-14）

- 用户已批准 [工程门槛 v1.2](10-threshold-v1.2.md)：混合串 App RSS 峰值仍 ≤3.5 GiB，尾值改为 ≤ 同轮峰值的 65%。用于最终候选新采的共用混合串；旧 C33 失败不改判，阶段 B 继续。
- 旧轮与窄修记录见 [C33 交接](../../archive/2026-12-13-accelerate-lens-blur-with-metal/HANDOFF.md)；本轮不重开 C33 服务窄修，只在现有冻结候选上按 v1.2 采证。

## T07 · 核对前置并冻结候选（已确定）

### 最终候选
- **源码基线**：HEAD `9938f22041096b5f01ff9d18296f82d046320cb7`。该提交 message 为 `docs(c33)`，但一并提交了此前工作树的 C33 完整实现切片（Metal 行带执行、取消信号、生产者/生命周期）+ TIFF Clippy 修正 + from_vec 窄修回退；from_vec 回退后工作树无净产品源码改动，是唯一干净且含全部 C33 实现的源码状态。
- **候选包**：`artifacts/release-evidence/c23b-final-9938f22/LumiCraft.app`，主可执行 SHA-256 `4622ab56f7bb4bbfa597c5adf4b0c6ff5de55751882a3e1f1e9c4c063cf693e2`（identity.json 登记）。
- **构建日志**：`artifacts/c23-verification/release/build-b-final.log`。构建命令：`CARGO_TARGET_DIR=artifacts/c23-verification/release/build-target npm run tauri -- build --bundles app --target aarch64-apple-darwin --ci -- --locked`。
- **包内资源身份**：Metal shader `c33.metal.r1` 经 `include_str!` 内嵌（本机只有 CommandLineTools，无独立 metallib，与 C33 README 一致）；随包 `DepthSmall.mlmodelc`、`SkySegSmall.mlmodelc`。运行回执前缀 `lens-kernel:metal:c33.metal.r1:...`，实际应用后端须由前台 launch 事件确认。

### 为什么不用 C33 旧包
- C33 留存候选 `9c915bde…`（strip-r1，失败候选，源码缺后续 TIFF/行带修正）与 `a0735355…`（fromvec 窄修①，已回退）均与当前源码不同。按 D4「只复用同候选、配置、协议、快照及完成端点的证据」，其真机性能数字（Fit p95 788ms、100% 679ms、原尺寸 15.4s、混合串 4/4）**不迁移为最终候选证据**。

### D4 前置同目标对照（已核）
- `crates/lumicraft-service/tests/c33_metal_conformance.rs` 断言绑定 `lens-kernel:metal:c33.metal.r1:src/mli...`，与最终候选 shader 版本一致；该测试为同构建、同照片、同确认深度内容身份、同焦点/强度/目标的 CPU↔Metal 确定性对照。门禁通过后即证明前置同目标对照适用于本候选（T10 已完成：真机 5/5 + 生产者 5/5，线性 1.8e-7、量化逐点一致）。

## 环境能力边界（实测，非推断）

| 能力 | 结果 | 对阶段 B 的影响 |
| --- | --- | --- |
| `ps` 取 RSS | 2026-12-14 17:06 实测恢复可用（`ps -axo pid,rss,comm` rc=0）；早前受限记录（`Operation not permitted`）为当时环境暂时状态 | RSS 按 v1.2 由 18:52 混合串正常采到（394 样本、批终后 10 s 覆盖） |
| `sandbox-exec` 网络拒绝 | 2026-12-14 18:24 复核恢复可用：`sandbox-exec -p '(version 1)(allow default)(deny network*)' /bin/echo` rc=0，守卫探针普通 rc=0 / 受限 rc=1（`PermissionError: Operation not permitted`，见各 run 的 `offline-probe.json`）；17:05 记录的 rc=137 为当时环境暂时状态 | **禁网腿已由 agent 代跑**（手势、链、A/B、JPEG、混合串均在 `C33_NETWORK_DENIED=1` 下启动） |
| AX 窗口读取 | 2026-12-14 17:05 实测恢复可用：`AXWindow` 可读、完整控件树（滑杆/文本/按钮）可见；早前「两次冒烟无窗口」为当时环境暂时状态 | 全部真机 GUI 腿在 agent 环境完成 |
| 源码门禁 | 可在本环境跑（`CARGO_NET_OFFLINE=true RUST_TEST_THREADS=1 ./scripts/check.sh`） | T11 门禁在此完成 |
| 测量负载 | 2026-12-14 18:24 复核：无远程会话、无采集句柄，WindowServer 仍约 46–50%——主源为 Qoder 本体 UI 渲染（其 Helper 进程合计约 35–40%），关闭其他应用无效 | 见下节「干净窗口」处理 |

### 干净窗口的获得（2026-12-14 18:35）

- **做法**：用 AX 对 Qoder 进程设 `AXHidden=true`（进程与会话保留、agent 继续执行），WindowServer 由 ~48% 降至 **4–8%**、load ~1.8，达到 [09](09-frontstage-runbook.md) §0 的干净环境要求；18:51 全部计分腿完成后恢复 `AXHidden=false` 并核 `open -a` 窗口复原。
- **18:24–18:33 的 v12 首采在负载环境进行，只登记为负载参考、不计分**：冷开 RAW max 3726（>3650 失败）/普通 max 3404；EV raw-100 4/5 有效（p95 250）、raw-60 4/5（525）。18:35 起以新输出名（v12b/v12c/v12d、b11）在干净窗口重采全部计分腿，未覆盖失败轮。
- **取证驱动健壮性修复（不改轨迹与端点口径）**：EV 驱动在每轮开始前重新置前应用（`A.app_frontmost`+`AXRaise`）——18:35–18:41 观测到轮间激活被后台进程抢走时，第一次 mousedown 被系统当作「激活窗口」吞掉、整轮静默丢失（traces 仅 4 次 gesture，而 JS 帧仍在）。修复前后有效轮的值按原口径照录，失效轮保留（raw-100-v12b、raw-60-v12b/v12c）。

## 远程会话负载下的首采（2026-12-14 17:00–17:11，不作判据）

用户 2026-12-14 确认当时正通过 UURemote 远程使用本机，决定回本机前台后再测；下列数字仅作「远程会话负载下」参考，**不签判据、不与阶段 A 干净基线比较**：

- 冷开（`baseline/cold-open-b/`，最终候选 `4622ab56…`，两轮共 12 有效轮）：RAW [3724,3723,3726,3774,3808,3800] max **3808**；普通 [3557,3613,3629,3686,3616,3677] max **3686**。均超锁定门槛 3650/3415；偏差集中在 JS 时钟开始前的启动段（首帧 JS 时刻仅差 12–17 ms）。
- EV 四格（`baseline/{raw,ordinary}-{60,100}-b/`）：raw-100 p95 **301**（门槛 246；5/5、拒绝 0、候选帧 15≥11）；raw-60 p95 **381**（门槛 532，反而更快）；ord-100 p95 **397**（门槛 376；候选帧 10<11）；ord-60 p95 **465**（门槛 430；仅 3/5 轮、候选帧 8<9）。
- 归因说明：WindowServer ~50% CPU 直接影响 Core Animation 提交与帧调度，毫秒级端点（冷开首帧、EV 确认 draw）对其敏感；raw-60 反向变快佐证是负载相位漂移而非单一构建回归。散景 Metal 出片与混合串等秒级/分钟级判据余量大，同样待干净环境重采。
- 脚本已加阶段 B 隔离输出（`cold-open-b/`、`bokeh-gesture-b/`、`mixed-full-b/`，EV 用 `b` 后缀），阶段 A 数据未被覆盖。

## T08 / T09 / T10 · 计分腿结果（2026-12-14 18:35–18:51，干净窗口）

候选：`artifacts/release-evidence/c23b-final-9938f22/LumiCraft.app`，主可执行 SHA-256 `4622ab56f7bb4bbfa597c5adf4b0c6ff5de55751882a3e1f1e9c4c063cf693e2`（各 summary `buildBinSha256` 一致）。原始数据在 `artifacts/c23-verification/short-trace/baseline/` 与 `artifacts/c33-verification/short-trace/`；运行日志副本在 `artifacts/c23-verification/frontstage/`。

### 冷开（对应 C23-02 / B11 冷开）

`C23_COLD_RUN=cold-open-v12b python3 c23_cold_open.py 3`（每源 3 轮，独立 HOME），B11 补 2 轮 `cold-open-b11`（每源合计 5 次）。

| 源 | 逐轮 ms（v12b + b11） | max | 锁定 | 结论 |
| --- | --- | --- | --- | --- |
| RAW `_DSC3073.NEF` | 3423 / 3320 / 3316 + 3318 / 3278 | **3423** | ≤ 3650 | **通过**（5/5 有效） |
| 普通 `DSC_0055.JPG` | 3209 / 3209 / 3216 + 3171 / 3168 | **3216** | ≤ 3415 | **通过**（5/5 有效） |

### 无导出 EV 四格（对应 C23-02 / B11「共通 EV」）

48 槽非夹限三角波、4 s/轮、5 轮；确认帧窗 commit+2 s。有效轮输出 `{source}-{view}-v12b|v12c|v12d`；失效轮（4/5）保留为 raw-100-v12b、raw-60-v12b/v12c。

| 组 | 逐轮 ms | p95 | 锁定 | 有效轮 | 最少候选帧（门槛） | 拒绝 | 结论 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| RAW 100%（v12c） | 230/248/234/251/237 | **251** | ≤ 246 | 5/5 | 16（≥11） | 0/0 | **未通过**（+5 ms） |
| RAW Fit（v12d） | 543/367/363/368/362 | **543** | ≤ 532 | 5/5 | 10（≥9） | 0/0 | **未通过**（+11 ms） |
| 普通 100%（v12b） | 375/373/373/370/371 | **375** | ≤ 376 | 5/5 | 11（≥11） | 0/0 | **通过** |
| 普通 Fit（v12b） | 414/426/424/442/419 | **442** | ≤ 430 | 5/5 | 9（≥9） | 0/0 | **未通过**（+12 ms） |

- 判读：四格帧数与预算/站点拒绝全部达标；三格 p95 超 C23 工程锁 5–12 ms（约 2–3%），全部 5/5 有效、无失效轮掺入。与阶段 A fix2 的锁定值同机对照方向一致（+5～+12 ms、单格 −1 ms），**按 D4 保留失败，不放宽门槛**；未在本轮授权内做定向性能修复。
- 备注：EV 轮 diag 中 `taskLedger.dropped` 为有界账本环形丢弃计数（`ledger.rs` 明示「超出上限丢弃最旧事件并累加」），48 槽轨迹大量预览事件会顶满环形缓冲；EV 判据不含账本连续性，正式账本项以混合串为准（0 丢弃、无缺段）。
- 18:24 负载环境首采（v12 后缀）仅作参考：raw-100 p95 250（4/5）、raw-60 525（4/5），不计分。

### 24MP 散景手势（对应 C23-03 / C33-02）

`C33_NETWORK_DENIED=1 C33_GESTURE_RUN=bokeh-gesture-v12b python3 c23_bokeh_gesture.py`（c33 版驱动，禁网守卫 `baselineConnectionRc=0 / guardedConnectionRc=1`）。冻结手势组焦点 `(0.5234783,0.5873969)`，强度在 81/83 间交替。

| 腿 | 逐轮 ms | p95 | 门槛 | 结论 |
| --- | --- | --- | --- | --- |
| Fit 真拖确认 | 787/771/794/803/760 | **803** | ≤ 2833 | **通过**（5/5） |
| 100% 真拖确认 | 660/672/683/675/663 | 683 | 5/5 无隔离出帧并报告 p95 | **通过**（5/5；无 `frame_quarantine`） |

说明：本腿 `web_attributed=False`（WebContent 子进程未完成归属，属 RSS 归属腿缺证），不影响手势判据；WebContent RSS 以混合串为准。

### 24MP 原尺寸 PNG 三轮（对应 C23-03 / C33-01/02）

`C33_NETWORK_DENIED=1 python3 c23_bokeh_chain.py 3 4`（chain-4/5/6，远焦链焦点 `(0.4357488,0.6443299)`、强度 82）。

| 轮 | GUI 墙钟 | export_batch.ms | 尺寸/方向 | maxdiff（对未散景） | Metal 回执 |
| --- | --- | --- | --- | --- | --- |
| 4 | 16.1 s | 4725 | 4020×6028 / 1 | 188 | rev 2，`completed=1`，`c33.metal.r1` |
| 5 | 16.1 s | 4722 | 同上 | 188 | 同上 |
| 6 | 16.1 s | 4753 | 同上 | 188 | 同上 |

- 锁：逐次与最大 GUI 墙钟 max ≤ 431.9 s → 16.1 s **通过**；≤2833 秒级余量远超。三份 PNG 逐字节相同（`808cfd87…`，与 12-14 早前同配方单张一致）。
- 独立读回（`c33_readback_a_v12.py baseline 4`）：`a-png-readback-v12-4.json`，三窗纹理比 0.3801 / 1.0000 / 1.0000，与阶段 A 同配方读回一致（该远焦配方下三窗非近景见证，A 近景见证见 C33 交接的预登记近焦轮）。
- 回执绑定（`c33_single_receipts_v12.py baseline 4`）：`single-receipts-v12-4.json`；每轮 claim→`export.formed_and_written`→published 同票据包含（4.72–4.75 s），`core.completed=1`、`backend=lens-kernel:metal:c33.metal.r1:…:Apple M5 Pro`。

### 混合串（对应 C23-02 / C23-03 / C33-03，v1.2）

`C33_THRESHOLD_VERSION=v1.2 C33_MIXED_RUN=mixed-c23b-v12-20261214-184857 C33_NETWORK_DENIED=1 python3 c33_mixed_d3.py`，随后 `c33_verify_d3.py … --threshold-version v1.2 --expected-bin-sha256 4622ab56…` → `d3-verdict-v1.2.json` **全部判据为 true**：

| 判据 | 结果 |
| --- | --- |
| 批导 4/4 发布、A（bokeh）首发、0 失败、账本连续 | ✓（A claim→published **4.68 s**，内容区间 4.67 s，含 Metal 完成与正式发布） |
| 三类同窗 | ✓ 手势窗口 530 ms 内：A 实际成像/编码、人物供应者 283.8 ms、人物代理 69.9 ms 交叠；有效候选与确认帧实际绘制 |
| 批中切 B 方案、两份成片独立读回 | ✓ bokeh vs 中性 max 164、ordinary vs 中性 max 45、ordinary vs B max 59（风格方案可区分） |
| 比较生效侧 | ✓ 双侧 `completed`+`bypass`，实际 compare draw 各侧身份齐 |
| **App RSS v1.2** | **峰值 2,297,328 KiB ≤ 3.5 GiB（3,670,016）**；**尾值 1,254,896 KiB，100×尾值 = 54.62% ≤ 65%**；394 样本、批终态后 10 s 覆盖完整；WebContent 峰/尾 220,144/220,016 KiB |
| 禁网（引擎进程级） | ✓ offline 守卫 rc 0/1 `PermissionError` |
| 预算/站点拒绝 | ✓ 0 / 0 |

旧两轮（strip-r1 62.9%、fromvec-r1 63.3%）仍按 v1.1 失败保留，**未重打分**；本轮不是旧轮追认，也不改变 C24 放行条件。

### T10 · B11 同口径结论（逐组）

| 组 | 本候选轮 | 结论 |
| --- | --- | --- |
| 共通 EV · RAW 100% | raw-100-v12c（5/5，p95 251） | C05 相对式上限 max(1.25×264, 264+30)=330 → **可复用，达标**（C23 工程锁 246 仍超，见上） |
| 共通 EV · RAW Fit | raw-60-v12d（5/5，p95 543） | 上限 max(1.25×441, 441+30)=551.25 → **可复用，达标**（C23 锁 532 超 11 ms） |
| 共通 EV · 普通 100% | ordinary-100-v12b（5/5，p95 375） | 上限 max(1.25×384, 384+30)=480 → **可复用，达标** |
| 共通 EV · 普通 Fit | ordinary-60-v12b（5/5，p95 442） | 上限 max(1.25×503, 503+30)=628.75 → **可复用，达标** |
| 冷开（原协议 5 次） | v12b×3 + b11×2 = 5/源 | **可复用/已补齐**；RAW max 3423、普通 max 3216 |
| 点调色/全质感新路径组 | 无同候选驱动，未采 | **保留阻塞**（C05-only 场景、历史 B11 未签收；不以部分分组代签全部 B11） |

C04 旧构建基线（`fa1e05c`）与本候选构建不同，只按 B11 原相对式使用，不代签最终候选；C05 归档 B11 整体仍未签收，本表只给 C23 适用组结论。

### C33 T12 回填项（同候选，证据在 `artifacts/c33-verification/short-trace/`）

| 腿 | 结果 | 证据 |
| --- | --- | --- |
| A 预登记近焦质量窗（非计分） | 焦点 `(0.5484,0.6683)`/强度 82；纹理比 **0.9739 / 0.2764 / 0.6271**，PNG SHA `297032da…`——与 C21 预登记见证逐位一致；Metal full 回执 rev 2 | `a-quality-near-final/texture-windows.json` |
| B 发丝准确窗口（不导出） | 焦点 `(0.6202,0.3302)`/强度 83；最大差 26；发丝/发隙可辨，无新增连续亮边、重影、串色（`lens.png`、`difference-x6.png` 检视） | `b-window-final/evidence.json` 与两图 |
| 小夹具限长边 JPEG 正式发布 | 1600×1067 夹具 → PNG 参考 + JPEG 长边 2048 同冻结 rev 2；JPEG 解码 1600×1067、ICC 在、平坦块通道最大 1/2（≤5）、尺寸=回执=参考；两批 published、`fit`/`full` Metal 回执、attempt 1、`completed=1` | `jpeg-fixture-final2/{result.json,readback.json,out/}` |

## T11 · 门禁（通过；同候选复用）

- 命令：`CARGO_NET_OFFLINE=true RUST_TEST_THREADS=1 ./scripts/check.sh`，日志 `artifacts/c23-verification/check-b-final.log`（2026-12-14 17:02，HEAD `9938f22` 冻结源码）。
- 结果：**all gates: ok**；hygiene ok；Rust 全套（core 278、service 等）通过，其中 `c33_metal_conformance`（CPU↔Metal 同目标 5/5）、`c33_default_backend`、`c33_gpu_budget`、`c33_lens_producer`、`c33_lens_export`（限长边 JPEG 冻结→发布→读回 4/4）、`c33_lifecycle_tests` 等随门禁通过；node 217/217，0 失败。
- 适用性：门禁后仅改验收文档与本机取证驱动（`artifacts/` 下脚本），**产品源码零改动**（`git status crates apps` 为空、HEAD 未变）。该日志同时作为 C33 T13 的同候选门禁证据复用；门禁通过不等于性能判据通过。

## T12 · 交接（判据 → 结论 → 证据路径）

| 判据 | 结论 | 证据 |
| --- | --- | --- |
| C23-01 基线与门槛 | **按 D4 不签过（维持）**：散景 100% CPU 行阶段 A 缺证已由 C33 Metal 补齐，但 C23-01 本身不改判 | 05 表、07 交接 |
| C23-02 冷开 | **通过**（RAW 3423≤3650、普通 3216≤3415） | `baseline/cold-open-v12b/`、`baseline/cold-open-b11/` |
| C23-02 EV 四格 | **未通过**：RAW 100% 251>246、RAW Fit 543>532、普通 Fit 442>430（各 5/5 有效）；普通 100% 375≤376 通过 | `baseline/{raw-100-v12c,raw-60-v12d,ordinary-100-v12b,ordinary-60-v12b}/summary.json`；失效轮 v12b/v12c 保留 |
| C23-02 混合项目（切图/双方案/TIFF 局部/风格/散景批项/分析叠加） | **通过**：4/4 发布、三类同窗、双方案切换、两份成片读回可区分、RSS v1.2 峰 2.30 GiB/尾比 54.62%、拒绝 0 | `c33-verification/short-trace/mixed-c23b-v12-20261214-184857/d3-verdict-v1.2.json` |
| C23-03 24MP Metal 单项 | **通过**：三轮 16.1 s≤431.9 s、Fit p95 803≤2833、100% 5/5 无隔离（683）、Metal 回执与独立读回齐 | `short-trace/baseline/bokeh-chain-{4,5,6}/`、`a-png-readback-v12-4.json`、`single-receipts-v12-4.json` |
| C23-03 并发（复用混合串） | **通过**：A 批项 Metal 实发、三类同窗、资源按 v1.2 | 同上 mixed |
| B11 适用组 | 四格 EV 按 C05 相对式全部达标（可复用）；冷开 5 次/源齐；点调色/全质感组保留阻塞 | 本页 T10 节 |
| 候选与包身份 | `9938f22` 源码、`4622ab56…` 主可执行；包内嵌 `c33.metal.r1`、`DepthSmall.mlmodelc`、`SkySegSmall.mlmodelc` | `release-evidence/c23b-final-9938f22/identity.json` |
| 发布覆盖 | **未定**（最低机型/macOS 单列留空），不写成已验证 | — |

**C23 整体结论：C23-02 未通过（EV p95 3 格超锁定值 5–12 ms），C23-01 维持不签，C23-03 通过。C23 不归档，不代签 C24；EV 超限项交用户决定是否另立项定向修复（本机工程结论，不改门槛）。**

C33 侧：T12 全部回填项已齐（A/B/JPEG/24MP/混合），T13 复用同候选门禁，T14 交接见 C33 归档 HANDOFF 的 v1.2 回填段。发布覆盖未定或缺证照实保留。
