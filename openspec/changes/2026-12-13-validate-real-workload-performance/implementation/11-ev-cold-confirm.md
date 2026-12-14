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

| 组 | 逐轮 ms | p95 | 锁定 | 有效轮 | 结论 |
| --- | --- | --- | --- | --- | --- |
| RAW 100% | — | — | ≤ 246 | — | 待跑 |
| RAW Fit | — | — | ≤ 532 | — | 待跑 |
| 普通 100% | — | — | ≤ 376 | — | 待跑 |
| 普通 Fit | — | — | ≤ 430 | — | 待跑 |

## 跑后回填

- 在 [08](08-phase-b.md)「阶段 B 收口决策」决策 1 下登记结果，更新 C23-02 状态与 [tasks.md](../tasks.md) T08 勾选（仅当按第 3 条通过）。
