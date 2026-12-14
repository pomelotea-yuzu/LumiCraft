# 11 · EV 四格冷机确认轮（预登记，待跑）

2026-12-14 预登记，用户同日批准本记录与判定规则（[08](08-phase-b.md) 决策 1）。候选沿用最终冻结包，**不新建包、不改源码、不改门槛**。

- **候选**：`artifacts/release-evidence/c23b-evfix-adaa8f72/LumiCraft.app`，主可执行 SHA-256 `adaa8f727b8aef697e511424a5389aaebb3f7b5ca1d14a10a4f5305e5ca0987c`（`5d0f138` 源码）。
- **触发**：阶段 B 两轮 EV 计分（`v12fix`／`v12fix2`）raw 两格 p95 超锁定值，失败轮均为慢模式（松手落在在途渲染，commitΔ≈帧长），并伴随本会话内渲染漂移（同负载 raw-100 帧 renderUs 230→253 ms）。用户决定不以此判死、也不启动预览交付重排，按同一锁定协议补一次冷机确认轮。

## 前置（全部满足才计为有效确认轮；否则只登记为负载参考）

1. **冷机**：距登录不足约 30 分钟，期间未跑构建／导出／压测；`pmset -g therm` 无热警告；接通电源、非低电量模式。
2. **干净窗口**（用户操作；agent 不切换 Qoder 可见性）：`ps -axo %cpu,comm -r | head -5` 中 WindowServer 个位数 CPU、`uptime` load < 3。
3. **无远程会话／屏幕共享**（见 [09](09-frontstage-runbook.md) §0）。
4. 运行前 `shasum -a 256 -c` 核对候选 SHA。

## 命令

本机一条命令（脚本属本地取证驱动，`artifacts/` 下不入库；自动核 SHA、记环境快照、四格用新输出名 `v12cold`，不覆盖旧轮）：

```sh
/Users/yangzhicheng/Developer/project/LumiCraft/artifacts/c23-verification/frontstage/run-ev-cold-confirm.sh
```

等价手工命令（仓库内可复现）：

```sh
cd /Users/yangzhicheng/Developer/project/LumiCraft
export PYTHONDONTWRITEBYTECODE=1
export C23_APP="$PWD/artifacts/release-evidence/c23b-evfix-adaa8f72/LumiCraft.app/Contents/MacOS/lumicraft-desktop-proto"
printf '%s  %s\n' adaa8f727b8aef697e511424a5389aaebb3f7b5ca1d14a10a4f5305e5ca0987c "$C23_APP" | shasum -a 256 -c -
python3 artifacts/c23-verification/short-trace/c23_ev_baseline.py raw 100 v12cold
python3 artifacts/c23-verification/short-trace/c23_ev_baseline.py raw 60 v12cold
python3 artifacts/c23-verification/short-trace/c23_ev_baseline.py ordinary 100 v12cold
python3 artifacts/c23-verification/short-trace/c23_ev_baseline.py ordinary 60 v12cold
```

- 日志：`artifacts/c23-verification/frontstage/ev-{raw,ordinary}-{100,60}-v12cold.log` 与 `ev-cold-preamble.log`。
- 逐轮数据：`artifacts/c23-verification/short-trace/baseline/{raw,ordinary}-{100,60}-v12cold/summary.json`。

## 判定（预登记，跑后不改）

1. 四格照 v1.1 锁定值**严格判定**：p95 = max(5 轮)、有效轮 5/5、最少候选帧达标、预算／站点拒绝为 0；门槛 raw-100 ≤ 246、raw-60 ≤ 532、ord-100 ≤ 376、ord-60 ≤ 430 ms。不引入分布判定等新口径。
2. 与既有两轮（`v12fix`、`v12fix2`）合并登记；失败轮保留，不覆盖、不挑选。
3. **若确认轮四格全部不超锁**：EV 子项按重复采样判通过（既有失败轮保留为历史轮与成因记录），C23-02 更新为「EV 通过（确认轮）；混合 RSS 按决策 2 通过」。
4. **若确认轮仍有超锁**：逐轮标注模式（快／慢）与 renderUs；C23-02 维持未通过，由用户在「接受现状（附证据）」「预览交付重排立项」之间决定。

## 结果（待跑后回填）

### 2026-12-14 20:05 首跑（前置不满足，只登记为负载参考，不计分）

环境快照（`artifacts/c23-verification/frontstage/ev-cold-preamble.log`）：开机 **2 分钟**，load **15.79**（XprotectService 36.2% CPU 等启动任务），且 `UURemoteS` 有一条 **ESTABLISHED** 远程连接（违反前置 2／3）。按预登记规则本轮不计为确认轮，数据保留：

| 组 | 逐轮 p95 | 锁定 | 结论 |
| --- | --- | --- | --- |
| RAW 100%（v12cold） | 265 | ≤ 246 | 不计分（启动风暴 + 远程会话负载） |
| RAW Fit（v12cold） | 540 | ≤ 532 | 同上 |
| 普通 100%（v12cold） | 378 | ≤ 376 | 同上 |
| 普通 Fit（v12cold） | 436 | ≤ 430 | 同上 |

### 确认轮（v12cold2，2026-12-14 20:11 跑完）

环境快照（`ev-cold-preamble.log`）：开机 8 分钟、load **1.86**、WindowServer **5.0%**、无热警告、无屏幕共享；`UURemoteS` 保留一条自开机起未变的 ESTABLISHED 中继连接（socket `0xc44fd463aa3bccf7`），当时无远程画面负载（WS 个位数）——按操作口径（WS 个位数、load<3）计为干净窗口，边界如实记录。候选 SHA 核对通过（`adaa8f72…`）。

| 组 | 逐轮 ms | p95 | 锁定 | 有效轮 | 结论 |
| --- | --- | --- | --- | --- | --- |
| RAW 100% | 229 / **269** / 234 / 219 / 215 | **269** | ≤ 246 | 5/5，拒绝 0，候选帧 ≥17 | **未通过**（单轮 269 尖峰；其余 4 轮 215–234 全部低于锁值） |
| RAW Fit | 343 / 339 / 339 / 339 / 343 | **343** | ≤ 532 | 5/5，拒绝 0 | **通过**（余量 36%） |
| 普通 100% | 370 / 368 / 368 / 369 / 364 | **370** | ≤ 376 | 5/5，拒绝 0 | **通过**（余量 6 ms） |
| 普通 Fit | 416 / 409 / 416 / 408 / 410 | **416** | ≤ 430 | 5/5，拒绝 0 | **通过**（余量 14 ms） |

**确认轮判定（按预登记规则）**：此轮为本机迄今最健康的测量（raw-100 四轮 215–234 ms，快于此前所有轮次 230–253；raw Fit 343 远低于历史快/慢两簇）。**C23-02 的 EV 子项维持未通过**（raw-100 269 > 246，单轮尖峰；p95=max 判法如实执行）。两轮确认数据与既有轮次全部登记：`v12fix`／`v12fix2`（2026-12-14 傍晚）、`v12cold`（启动风暴，参考）、`v12cold2`（本轮）。

**用户决定（2026-12-14）：接受现状（A）。** C23 按「未通过即归档」处置：EV raw-100 以「未通过（已知单轮尖峰边界）」记入交接并交 C24 复核；不启动预览交付重排（async 实验已证伪）。确认轮测试规则与门槛数值不改，已登记轮次不重打分。

## 跑后回填

- 在 [08](08-phase-b.md)「阶段 B 收口决策」决策 1 下登记结果，更新 C23-02 状态与 [tasks.md](../tasks.md) T08 勾选（仅当按第 3 条通过）。
