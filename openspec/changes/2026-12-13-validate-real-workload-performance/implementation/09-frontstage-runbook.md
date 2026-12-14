# 09 · 阶段 B 计分腿执行清单（干净环境）

> 本页给阶段 B 真机计分腿的执行步骤（用户前台或 agent 代跑均可）。agent 内层环境唯一硬限制是 `sandbox-exec` 禁网被杀，禁网腿无法代跑。
> **2026-12-14 17:05 复测更新**：`ps` 与 AX 窗口读取在本 agent 环境已恢复可用，App 可启动并被 AX 驱动——GUI 腿（冷开/EV/散景/混合串）agent 可代跑，**前提是测量环境干净**（见 §0）。
> 下列各命令组在仓库根 `/Users/yangzhicheng/Developer/project/LumiCraft` 执行；`PYTHONDONTWRITEBYTECODE=1` 避免污染。

## 0. 环境前置（先做，否则数字不作判据）

**远程会话会通过 WindowServer 负载扭曲帧调度**：2026-12-14 17:00–17:11 实测 UURemote 活跃时 WindowServer 47–49% CPU、load ~3.5，冷开/EV 数字整体偏离阶段 A 干净基线（见 [08](08-phase-b.md)「远程会话负载下的首采」）。计分前必须：

```sh
# 1) 退出/断开 UURemote（或任何远程控制/屏幕共享）；确认无 ESTABLISHED 远程会话
lsof -nP -i 2>/dev/null | grep -i "uuremote\|screensharing" | head
# 2) WindowServer 应回到个位数 CPU、load 显著低于 3
ps -axo %cpu,comm -r | head -5; uptime
```

两项都干净后再开始计分腿；否则数字只能登记为「负载参考」。

## 0b. 前置核对（身份一致）

```sh
cd /Users/yangzhicheng/Developer/project/LumiCraft
export C23_APP="$PWD/artifacts/release-evidence/c23b-evfix-adaa8f72/LumiCraft.app/Contents/MacOS/lumicraft-desktop-proto"
export C23_SHA=adaa8f727b8aef697e511424a5389aaebb3f7b5ca1d14a10a4f5305e5ca0987c
export PYTHONDONTWRITEBYTECODE=1
printf '%s  %s\n' "$C23_SHA" "$C23_APP" | shasum -a 256 -c -
```

现行冻结候选为阶段 B 复测后的 evfix 包（`c23b-evfix-adaa8f72`，`5d0f138` 源码）；原 `c23b-final-9938f22`（`4622ab56…`）为历史候选，其执行记录保留于 [08](08-phase-b.md) 与下方两条执行记录。

校验失败不要开始，不覆盖 build-target 或历史证据目录。身份见留存包的 `identity.json`；后端以运行回执 `lens-kernel:metal:c33.metal.r1:...:Apple M5 Pro` 确认，不只看包配置。

## 1. T08 · 冷开 + EV 四格（对应 C23-02）

阶段 A 轨迹已冻结（48 槽非夹限三角波、4 s/轮、5 轮、1600×1000 DPR2、独立 HOME 冷开）。用同一候选重采。

```sh
C23_SHORT=artifacts/c23-verification/short-trace
C23_COLD_RUN=cold-open-v12 python3 "$C23_SHORT/c23_cold_open.py" 3
python3 "$C23_SHORT/c23_ev_baseline.py" raw 100 v12
python3 "$C23_SHORT/c23_ev_baseline.py" raw 60 v12
python3 "$C23_SHORT/c23_ev_baseline.py" ordinary 100 v12
python3 "$C23_SHORT/c23_ev_baseline.py" ordinary 60 v12
```
- 冷开 RAW／普通图各 3 轮，目标 max ≤3650／3415 ms；EV 四格门槛按 v1.1 未变项，确认四格有效轮各 5/5、`budget.rejects` 与 `c23RejectSites` 为 0，且输出 `buildBinSha256` 等于 `$C23_SHA`。
- 新输出用 `v12` 标识，与阶段 A 和旧远程会话数据分开；重复采样用新输出名，不覆盖失败轮。
- 阶段 B 收口决策 1 的**冷机确认轮**：见 [11](11-ev-cold-confirm.md)；本机一条命令 `artifacts/c23-verification/frontstage/run-ev-cold-confirm.sh`（新输出名 `v12cold`，前置与判定规则已在 11 预登记）。

## 2. T09 · 24MP Metal 散景单项（对应 C23-03）

锁定远焦配方（C33 已冻结：focus/depth/强度 82；手势组按组记录），A 图 `picture1.jpg` sha `a1017da5…`。

```sh
C33_NETWORK_DENIED=1 C23_GESTURE_RUN=bokeh-gesture-v12 python3 "$C23_SHORT/c23_bokeh_gesture.py"
C33_NETWORK_DENIED=1 python3 "$C23_SHORT/c23_bokeh_chain.py" 3 4
```
- 散景单项在用户本机前台用禁网启动探针，守卫失败时不把普通联网轮当成 C33 计分证据。
- Fit／100% 各 5 轮：Fit p95 ≤2833 ms，100% 须 5/5 无隔离出帧并报告 p95。三轮 PNG 写入 `bokeh-chain-{4,5,6}`，重采前改起始号以留存上一轮。
- 三轮原尺寸 PNG 核 4020×6028、方向正确、同候选中性对照证明带散景；代表成片优先从已发布计分轮独立读回，不重复导出。C33 锚区质量窗口另核，不拿近焦见证作远焦计分。

## 3. T08/T09 · C23/C33 共用禁网混合串

```sh
C33_SHORT=artifacts/c33-verification/short-trace
RUN_ID="mixed-c23b-v12-$(date +%Y%m%d-%H%M%S)"
C33_APP="$C23_APP" C33_EXPECTED_BIN_SHA256="$C23_SHA" C33_THRESHOLD_VERSION=v1.2 \
  C33_MIXED_RUN="$RUN_ID" C33_NETWORK_DENIED=1 python3 "$C33_SHORT/c33_mixed_d3.py" &&
python3 "$C33_SHORT/c33_verify_d3.py" "$C33_SHORT/$RUN_ID" \
  --threshold-version v1.2 --expected-bin-sha256 "$C23_SHA"
```
- 核 4/4 发布、0 失败、A 首发、同执行／发布回执、三类实际工作同窗、有效照片帧、B 切换和比较生效侧；读回风格和 24MP 散景两份成片，不重复跑 C23 的旧阶段 A 混合驱动。
- [v1.2](10-threshold-v1.2.md) 同轮核 **App 峰值 ≤3.5 GiB、尾峰比 ≤65%**。从正式批终态采至 10 s；App 与归属 WebContent 分列，不抬峰、不延尾、不改用 physical footprint。
- 查看 `$C33_SHORT/$RUN_ID/d3-verdict-v1.2.json`、`rss-samples.jsonl`、`terminal-observed.json` 和 `offline-probe.json`。脚本非零或缺证照录；禁止拿旧版 50% 的轮次重打分。

## T10 · B11 同口径补缺

B11 原协议见 [01-protocol-freeze.md](01-protocol-freeze.md) §4 与 `archive/2026-12-03-deliver-basic-adjustments/design.md#b11--绘制节拍与性能`。
- 原 C04 基线为旧构建 `fa1e05c` + 不同探针，跨构建只作口径参考，不代签最终候选；普通/RAW × Fit/100% 四组须在最终候选按原协议逐组判可复用或补缺。
- 本轮新候选的四格 EV 已由上面 EV 基线腿同口径采集（普通/RAW × Fit/100%，48 槽、4 s/轮、5 轮、p95），可直接作为 B11「共通 EV 无导出」的本候选轮；不足的原协议分组只补缺组及不满足原轮次的冷开，不以混合轨迹或部分分组代签全部 B11。
- 每组结论（可复用/补缺/阻塞）回填 [08](08-phase-b.md) 与 [C23-02](../specs/macos-image-pipeline/spec.md#scenario-c23-02-同一正式候选在真实混合项目下达标) 单列结论。

## 收口（前台跑完后由 agent 汇总）

1. 把各腿 `summary.json`/`evidence.json`/成片读回路径登记进 [08](08-phase-b.md) 的判据→结论→证据路径表。
2. 回填 v1.2 同轮 RSS 的通过、失败或缺证，以及 [C33 交接](../../archive/2026-12-13-accelerate-lens-blur-with-metal/HANDOFF.md) 所列剩余项；新门槛只改变工程序列中的这一项，不自动通过其余判据。
3. 全量门禁日志在 `artifacts/c23-verification/check-b-final.log`；前台若改动源码再重跑一次。
4. 更新 C23 与 C33 的任务和判据状态时只勾确已通过项。C33 不需要为共采移回活动目录，C23 继续至交接，C24 放行仍独立。

## 执行记录（2026-12-14 18:35–18:51，agent 代跑，干净窗口，全部完成）

环境：18:24 首测发现 WindowServer ~48%（Qoder 本体渲染，关停其他应用无效）；18:35 起用户收工收起 Qoder 后 WindowServer 4–8%、load ~1.8，满足 §0（用户 19:15 更正：干净窗口来自用户操作，agent 的 AX `AXHidden` 与之重合，不作为归因；agent 不自行切换 Qoder 可见性）。18:24–18:33 的 v12 首采只作负载参考。禁网守卫在本轮可用（`offline-probe.json`：普通 rc 0 / 受限 rc 1 `PermissionError`），全部禁网腿 agent 代跑。

在 `/Users/yangzhicheng/Developer/project/LumiCraft` 依次执行（`PYTHONDONTWRITEBYTECODE=1`；`C23_APP`/`C33_APP` 均指向冻结候选 `/…/c23b-final-9938f22/LumiCraft.app/Contents/MacOS/lumicraft-desktop-proto`，运行前 `shasum -a 256 -c` 核过 `4622ab56…`）：

```sh
# §1 冷开 + EV 四格（干净窗口，v12b；B11 冷开补 2 轮）
C23_COLD_RUN=cold-open-v12b python3 artifacts/c23-verification/short-trace/c23_cold_open.py 3
C23_COLD_RUN=cold-open-b11  python3 artifacts/c23-verification/short-trace/c23_cold_open.py 2
python3 artifacts/c23-verification/short-trace/c23_ev_baseline.py raw 100 v12c   # v12b 4/5 失效轮保留
python3 artifacts/c23-verification/short-trace/c23_ev_baseline.py raw 60 v12d    # v12b/v12c 4/5 失效轮保留
python3 artifacts/c23-verification/short-trace/c23_ev_baseline.py ordinary 100 v12b
python3 artifacts/c23-verification/short-trace/c23_ev_baseline.py ordinary 60 v12b

# §2 散景手势 + 24MP 三轮（禁网；c33 版驱动，已支持 C33_APP）
cd artifacts/c33-verification/short-trace
C33_NETWORK_DENIED=1 C33_GESTURE_RUN=bokeh-gesture-v12b python3 c23_bokeh_gesture.py
C33_NETWORK_DENIED=1 python3 c23_bokeh_chain.py 3 4        # bokeh-chain-4/5/6

# 独立读回与回执（离线）
python3 c33_readback_a_v12.py baseline 4 --sha 4622ab56f7bb4bbfa597c5adf4b0c6ff5de55751882a3e1f1e9c4c063cf693e2
python3 c33_single_receipts_v12.py baseline 4 --sha 4622ab56f7bb4bbfa597c5adf4b0c6ff5de55751882a3e1f1e9c4c063cf693e2

# C33 T12 质量腿（禁网）
C33_NETWORK_DENIED=1 python3 c33_a_quality_final.py a-quality-near-final
C33_NETWORK_DENIED=1 C33_B_RUN=b-window-final python3 c33_b_window.py
C33_NETWORK_DENIED=1 C33_JPEG_RUN=jpeg-fixture-final2 python3 c33_jpeg_fixture.py

# §3 混合串（禁网，v1.2，只跑一次）
RUN_ID="mixed-c23b-v12-$(date +%Y%m%d-%H%M%S)"
C33_THRESHOLD_VERSION=v1.2 C33_MIXED_RUN="$RUN_ID" C33_NETWORK_DENIED=1 \
  C33_EXPECTED_BIN_SHA256=4622ab56f7bb4bbfa597c5adf4b0c6ff5de55751882a3e1f1e9c4c063cf693e2 \
  python3 c33_mixed_d3.py
python3 c33_verify_d3.py "$RUN_ID" --threshold-version v1.2 \
  --expected-bin-sha256 4622ab56f7bb4bbfa597c5adf4b0c6ff5de55751882a3e1f1e9c4c063cf693e2
```

结果与逐项判据→结论→证据路径见 [08](08-phase-b.md)「T08/T09/T10 结果」与 [T12 交接表](08-phase-b.md#t12--交接判据--结论--证据路径)。本轮实际混合串 RUN_ID：`mixed-c23b-v12-20261214-184857`（`d3-verdict-v1.2.json` 全判据 true）。

**取证驱动改动（仅本机脚本，不改产品源码）**：

- `c23_ev_baseline.py`：每轮开始前重新置前应用（`app_frontmost`+`AXRaise`）；轮间激活被抢时首击会被系统激活吞掉导致整轮静默丢失，修复只影响轮次完整性，不改 48 槽轨迹/端点/毫秒口径。
- `c33` 版 `c23_bokeh_gesture.py`/`c23_bokeh_chain.py`：`APP` 支持 `C33_APP`/`C23_APP` 覆盖（默认值不变），用于指向留存候选。
- 新增 `c33_readback_a_v12.py`、`c33_single_receipts_v12.py`（参数化起始轮与 SHA；执行区间改用 `c23WorkIntervals.export.formed_and_written` 按票据绑定）、`c33_a_quality_final.py`（近焦见证 + 回执断言）、`c33_jpeg_fixture.py`（小夹具限长边 JPEG 正式发布腿；`ui.DB` 指向本 run）。

## 执行记录（2026-12-14 19:10–19:35，evfix 最终候选复采）

**背景**：同包首轮计分发现 EV 四格 3 格 p95 超锁定值 5–12 ms。同构建 trace-off A/B 定位为 C33 T08 逐帧镜头回执（无镜头预览每帧约 3–4 ms），修复提交 `5d0f138`（`preview_flow.rs` 仅在有镜头附件时构建 `lens_trace`；测试契约同步）。门禁 `artifacts/c23-verification/check-b-evfix.log` all gates ok。新候选留存 `artifacts/release-evidence/c23b-evfix-adaa8f72/`，主可执行 SHA-256 `adaa8f727b8aef697e511424a5389aaebb3f7b5ca1d14a10a4f5305e5ca0987c`；旧候选 `c23b-final-9938f22`（`4622ab56…`）标注为历史版本。

```sh
export C23_APP="$PWD/artifacts/release-evidence/c23b-evfix-adaa8f72/LumiCraft.app/Contents/MacOS/lumicraft-desktop-proto"
export C33_APP="$C23_APP" C33_EXPECTED_BIN_SHA256=adaa8f727b8aef697e511424a5389aaebb3f7b5ca1d14a10a4f5305e5ca0987c
artifacts/c23-verification/frontstage/run-evfix-legs.sh   # EV×4 / 冷开×2 组 / 手势 / 链 7–9 / 读回 / A / B / JPEG
# EV raw 两格重采样（新名字，保留失败轮）
python3 artifacts/c23-verification/short-trace/c23_ev_baseline.py raw 100 v12fix2
python3 artifacts/c23-verification/short-trace/c23_ev_baseline.py raw 60 v12fix2
# 混合串（禁网 v1.2，两轮）
cd artifacts/c33-verification/short-trace
C33_THRESHOLD_VERSION=v1.2 C33_MIXED_RUN=mixed-c23b-evfix-20261214-192912 C33_NETWORK_DENIED=1 python3 c33_mixed_d3.py
C33_THRESHOLD_VERSION=v1.2 C33_MIXED_RUN=mixed-c23b-evfix2-20261214-193125 C33_NETWORK_DENIED=1 python3 c33_mixed_d3.py
# 各自 verify --threshold-version v1.2 --expected-bin-sha256 $C33_EXPECTED_BIN_SHA256
```

**结果**：冷开通过（RAW max 3377 / 普通 max 3279）；EV 普通两格通过（372≤376、423≤430），RAW 两格失败保留（慢模式轮；快模式 233/253、359/363 不超）；24MP 7–9 三轮 16.3 s/maxdiff 188/Metal 回执；手势 Fit p95 821、100% 5/5 无隔离 691；A/B/JPEG 全绿（与旧候选逐位一致）；混合串结构每轮全过，RSS v1.2 尾比 66.03%（败）/47.11%（过）两轮均有效。逐项见 [08](08-phase-b.md)「EV 复测与 evfix」。Qoder 可见性未由 agent 切换（干净窗口由用户提供；19:15 用户更正归因）。
