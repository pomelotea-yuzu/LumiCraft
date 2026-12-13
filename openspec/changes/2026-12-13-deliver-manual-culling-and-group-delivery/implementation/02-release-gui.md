# C22 · Release 真 GUI 证据（2026-12-13）

## 首轮构建身份（保留原证据）

- 二进制：`artifacts/c22-verification/bin/lumicraft-desktop-proto`
- 最终 sha256：`0441e780…`（以 `artifacts/c22-verification/build-identity.json` 为准）
- 构建命令：`cd apps/desktop && npm run build:release`，commit `4432ca3` + 本轮未提交源码改动。

## 首轮 T11 主串：PASS（15/15）

`artifacts/c22-verification/gui/c22_gui.py` → `artifacts/c22-verification/gui/run/gui.json`，15/15 passed：

- C22-01：目录开修无初始星标、展开选图、网格密度可达、打星 A/C、只看星标筛选。
- C22-04：双图比较选取模式、左右两张不同照片、查看比较、Esc 单层退出。
- C22-03：星标清单只列 A/C（无 B）、选目录只回填不出票、确认导出后 A/C 两份成片，独立读回均 320×192 原尺寸。

期间修复两处真缺陷：
1. 比较查看层未退掉网格的 top-layer 占用，导致 Esc 落在网格而非比较层（`production.js::openPhotoCompare`）；
2. C-tone 夹具带非法 EXIF orientation=0，出片 fail closed（夹具去坏 EXIF，非产品行为改动）。

## T12 两个原生退出短分支：PASS（2/2）

原构建未通过实机复验：标题栏关窗选择停止后，首项已落盘，但进程在原批工作者落定前退出（`artifacts/c22-verification/run-exit/native-eet28ynl/stop/branch.json`）。窄修将退出选择和任务落定分开，服务在批位归还前不推进保存门；macOS 应用菜单／⌘Q 走同一守门，保存放行并实际释放档案锁后才回入原生终结。未以空闲退出代签。

- 修复版 Release：`artifacts/c22-verification/exit-fix/bin/lumicraft-desktop-proto`，SHA-256 `7865b2b34b8cf99fb885045e9b94383f920207205f4c846f7286d0c0e20ede75`；基线 `2de08e8` 加本次修订，构建与差异摘要见同目录上一级 `build-identity.json`。
- 原生取证：`artifacts/c22-verification/run-exit/native-so017en9/exit.json`，两腿用同一构建、同一已登记组图输入，各自隔离本机应用数据和成片目录。使用真实工作者领取前接缝 `1:1`／`1:2`，超时放行；实际驱动各约 10 秒，不模拟回执。
- **⌘Q → 等待完成后退出**：确认显示在办批次 #1；选择后窗口仍在、接缝未放行、无成片及终态回执。放行后 `A-wave.png` 发布，原批 1 成功、0 未运行；任务门、保存门及档案释放后应用正常退出。
- **标题栏关窗 → 停止后退出**：批次 #1 首项已发布、次项待领；选择后窗口仍在，未提前报终态。放行后 `A-wave.png` 保留且摘要不变，`C-tone` 明确 `notRun`、未发布；任务门、保存门及档案释放后正常关窗。
- 两腿都按同一 Rust 时钟关联同批接纳、原生请求、用户选择、权威批终态、保存与档案释放，并记录实际进程退出码 0。定向回归：`c22_manual_culling` 7/7、`exit_controller`／`leave_controller` 4/4；不重复既有故障矩阵。

## 修复版同构建核对

只为满足同构建条件，用同一修复版补跑一次既有 T11 主串：`artifacts/c22-verification/t11-paired-smhmv9lw/gui.json`，15/15；独立读回两张 PNG 均 320×192，T11／T12 的二进制和原片摘要逐项相同。原首轮证据未覆盖。

修复后执行 `CARGO_NET_OFFLINE=true ./scripts/check.sh`，`all gates: ok`（含 205 项 Node 测试），记录 `artifacts/c22-verification/exit-fix/check.log`。只签 C22 本次原生退出与同构建主串，不代签 C24 的正式安装包放行。
