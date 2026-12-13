# C22 · Release 真 GUI 证据（2026-12-13）

## 构建身份

- 二进制：`artifacts/c22-verification/bin/lumicraft-desktop-proto`
- 最终 sha256：`7c2ca72d…`（以 `artifacts/c22-verification/build-identity.json` 为准）
- 构建命令：`cd apps/desktop && npm run build:release`，commit `4432ca3` + 本轮未提交源码改动。

## T11 主串：PASS（15/15）

`artifacts/c22-verification/gui/c22_gui.py` → `artifacts/c22-verification/gui/run/gui.json`，15/15 passed：

- C22-01：目录开修无初始星标、展开选图、网格密度可达、打星 A/C、只看星标筛选。
- C22-04：双图比较选取模式、左右两张不同照片、查看比较、Esc 单层退出。
- C22-03：星标清单只列 A/C（无 B）、选目录只回填不出票、确认导出后 A/C 两份成片，独立读回均 320×192 原尺寸。

期间修复两处真缺陷：
1. 比较查看层未退掉网格的 top-layer 占用，导致 Esc 落在网格而非比较层（`production.js::openPhotoCompare`）；
2. C-tone 夹具带非法 EXIF orientation=0，出片 fail closed（夹具去坏 EXIF，非产品行为改动）。

## T12 两个原生退出短分支：部分验证 / 待人工

- 服务级退出状态机：`c22_manual_culling` 6/6（代次、终结类型保留、留下/最终关闭仲裁、接纳门）；
- R05 领取后停止：`fix05_tests::c22_05_stop_after_claim_before_execute_never_publishes` 1/1；
- 领前受控接缝 `LUMICRAFT_C22_TRACE=1` + `LUMICRAFT_C22_GATE=1:1`（默认关闭、10s 超时放行、不持批锁、不模拟回执）已随 Release 构建；
- 真 GUI 脚本 `c22_exit_gui.py` 跑了 4 轮：第 3 轮观测到 gate 生效（批导出 ms=10030，停在领取前），但 ⌘Q/关窗的退出确认弹窗在自动化的时序窗口内未稳定捕获；第 4 轮导出未提交导致无在办可拦。脚本输出目录 `artifacts/c22-verification/run-exit/`（与 T11 的 `gui/run/` 隔离，避免互相清理）。

**结论**：退出守门的代码路径与定向证据齐备，但两个原生短分支的真 GUI 时序取证本轮未稳定命中，**记为 untested，不用空闲退出代签**。需人工按下列步骤验收后回填：

1. 隔离环境启动同 sha 二进制：`LUMICRAFT_DEV=1 LUMICRAFT_C22_TRACE=1 LUMICRAFT_C22_GATE=1:1 HOME=<隔离目录> <binary>`，打开组图，星标 A，导出星标提交（驱动停在领取前，约 10s）。
2. 在 10s 内按 ⌘Q：应弹「等待完成后退出／停止后退出／留下」。选「等待完成后退出」，10s 超时放行后 A 成片落盘，随后应用退出。
3. 另起 `LUMICRAFT_C22_GATE=1:2`，星标 A/C 导出，首项 A 落盘后第二项卡领取前；点标题栏关窗，选「停止后退出」：A 成片保留，C 不发布，批终态不把 C 报成功。

按 `docs/engineering/quality-backlog.md` 与规范终点如实保留该边界，不冒充通过。
