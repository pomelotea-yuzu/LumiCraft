# 04 · T12 正式候选与 C23 共采（进行中）

> 本页记录 T12 共采的**实际进度与卡点**，供下一会话直接接手。只写已发生的事实与证据路径；
> 未完成项明确标注，不冒充通过。规范验收（C33-01/02/03）仍以 spec 为准，本页不代签。

## 候选身份

- 构建：`npm run tauri -- build --bundles app --target aarch64-apple-darwin --ci -- --locked`，
  `CARGO_TARGET_DIR=artifacts/c33-verification/release/build-target`；日志 `release/build2.log`。
- 二进制 SHA-256：`d274e065289e6274f866f8fbf730a184d60499ab5042ada2d87809b3baf7ad26`
  （含第五轮分带核 + metallib；构建后工作树仅测试/文档变化，未再改产品代码）。
- 随包 shader：构建期预编译，运行期身份 `lens-kernel:metal:c33.metal.r1:mlib7001:Apple M5 Pro`
  （`session.jsonl` 的 `lens-backend` 事件，见各运行时 HOME 日志）。

## 已完成：A 原尺寸 24MP 散景三轮（T12 判据组）

| 轮 | 出片墙钟 | 成片字节 | maxdiff vs 未散景基线 | 证据目录 |
| --- | --- | --- | --- | --- |
| 1 | 15.0 s | 19840393 | 188 | `short-trace/baseline/bokeh-chain-1/` |
| 2 | 15.0 s | 19840393 | 188 | `short-trace/baseline/bokeh-chain-2/`（补跑） |
| 3 | 15.0 s | 19840393 | 188 | `short-trace/baseline/bokeh-chain-3/`（maxdiff 用 chain-2 基线跨轮独立补算） |

- 脚本：`artifacts/c33-verification/short-trace/c23_bokeh_chain.py`（由 C23 驱动复制并改 APP 路径）。
- 轮次日志：`baseline/chain-run.log`（1 轮 PASS 7/7；2/3 基线导出失败后补跑）、
  `baseline/chain-run-23.log`（补跑 2 轮 PASS 7/7 + 5/7，chain-3 仅缺基线对照）。
- C23 锁表判据 **max ≤ 431.9 s（GUI 墙钟）** 满足；对比 CPU 基线 188.8–431.9 s 提速约 12.6–28.8×。
- 三轮的 lens 出片均为同一字节数 19840393、maxdiff 一致 188：同候选、同快照、同配方可复现。
- 该组同时是 T08「至少一条既有计分腿实际装载随包资源并执行」的正式会话证据
  （session.jsonl 的 `mlib7001` 装载 + `export_batch` 发布 + 成片独立读回）。

## 未完成：Fit／100% 手势确认组（进行中，最大卡点）

### 已取得的正面证据（手动/脚本部分通过）

- 点焦→应用焦点→强度 83 的 GUI 主链在修好的脚本上连续多次通过（`焦点 (0.55, 0.67)，可应用`、
  `apply_focus` PASS、`strength=83`）。
- Fit 拖动 5/5 全部 `drag=True confirmed=True`（run7 日志），Fit 确认帧正常。
- **100% 首帧 1.7 s 到达、无 `frame_quarantine`**（run7：`enter100_recovered ax_after_s=1.7`、
  `enter100_first_frame=1.7`）；对照组 C23 CPU 基线为 149.75 s/帧并被隔离。
  ——即 C33-02 的 100% 必验路径**核心结论已目击**，但完整 5 轮 p95 尚未落表。

### 卡点：手势驱动脚本在轮次阶段静默退出

- 现象：`strength_82` 之后进入 `rounds()`，第一轮 `fit round` 打印前 Python 驱动**无 traceback
  退出**（run8/run9 两次），app 遗留需手工清理；`-X faulthandler` 未产生输出（疑似 ctypes/AX
  调用层异常导致解释器直接结束，而非 Python 异常）。
- run7 曾走完 Fit 5/5 与 100% 首帧（该次在 100% 滑杆等待上被我方 `TaskStop` 终止，非崩溃）。
- run9 的 app 日志显示到达了 `strength_83` 的同帧确认（seq4），之后无新 target——**轮次拖动未发生**，
  即卡在 `strength_slider(pid)` AX 查询或 `safe_drag.inside()` 检查附近。

### 已做的驱动修复（都在 `artifacts/c33-verification/short-trace/c23_bokeh_gesture.py` 副本里）

1. 窗口归位：`AXValueCreate(1, CGPoint(0,25))`（类型 1=CGPoint，此前误用 2=CGSize 导致窗口
   跑到屏幕底部）；归位成功 `window_resized (0, 33, 1510, 940)`。
2. 点焦：改用 C21 验证过的绝对点序列 `(629,680)/(415,616)/(431,399)`，并用「焦点 (」文本验收
   （run3–6 的失败全部由窗口在底部/坐标无效导致）。
3. `rounds()` 开头等强度滑杆恢复（100% 进入后 AX 树重建），失败打印 `AXSlider` 诊断。

### 下一步建议（按优先级）

1. 先查 `axlib` 在 AX 查询密集时的稳定性：给 `strength_slider`/`nodes` 加异常兜底与显式
   `os._exit` 记录；或在触控条拖动前用 `A.find` 预算的 frame 缓存（避免每轮重新查 AX）。
2. 若仍不稳，改为「点焦确认后用服务的正式入口逐轮改强度」不可行（GUI 判据要求真实拖动）；
   备选是给驱动加 watchdog 子进程，崩溃即重拉并续跑未完成轮次（证据按轮落盘）。
3. 100% 组跑完后，用 `c33_collect_receipts.py` 汇总 `lens-backend` 与 `c33LensExec`
   （脚本已写好：`short-trace/c33_collect_receipts.py`，扫描各 run 的 HOME 日志并写
   `lens-receipts.json` 与汇总）。
4. 最后跑混合并发串（`c23_mixed_full.py`，内含「并排比较」切方案，顺带覆盖 T12 的比较腿）。

## 产物地图

- 候选与构建：`artifacts/c33-verification/release/{build.log,build2.log,build-target/}`。
- 测量驱动：`artifacts/c33-verification/short-trace/`（C23 脚本副本，APP 路径已改到 C33 候选；
  `c33_collect_receipts.py` 为回执采集）。
- 24MP 三轮证据：`short-trace/baseline/bokeh-chain-{1,2,3}/` 与两份 run 日志。
- 手势尝试：`short-trace/baseline/gesture-run{1..9}.log`（run1–6 为驱动缺陷定位过程；
  run7 为最接近完整的一次：Fit 5/5 + 100% 首帧 1.7 s）。

## 交接注意

- 测量期间会接管鼠标/前台窗口，**不要并行操作桌面**；每轮启动独立 HOME。
- 清理：`pkill -f lumicraft-desktop-proto; pkill -f c23_bokeh_gesture`（崩溃后 app 会遗留）。
- 本页不重估产品行为：分带核的产品代码与测试全部绿（conformance/budget/export/default/
  lifecycle），候选二进制就是上表 15.0 s 的来源。
