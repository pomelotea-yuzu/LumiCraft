# FIX02 · 验证记录

日期：2026-12-05。范围：FIX02-01～04 的可达判据、真 GUI 前后对照与门禁。
证据原件在 `artifacts/fix02-verification/`（不入库）；脚本在
`~/Developer/tools/uiauto/fix02_lag_gui.py` 与 `fix02_analyze.py`。

## 1. 基线与修复的口径

同一台 macOS、同一 Release 二进制构建方式、同一 20 MP JPEG（`DSC_0055.JPG`，5568×3712）、
AX 固定窗口 1000×700（画布 696×602 CSS、DPR 2）、Fit 视图、非零局部强度 3.35。
每工具先建选区，再按固定 25 点／约 2 秒轨迹真实 CGEvent 拖动 5 次。
修复前后都带只观测探针（`prod_fix02_trace`），输入／覆盖／候选／出帧共用一个单调时钟。

基线冻结见 [`T01-baseline.md`](../../../../../artifacts/fix02-verification/T01-baseline.md)。
基线冻结后，回放脚本为让像素判据可判定做了两处微调：画笔笔迹改为每轮穿过中央固定区、按工具
分设强度（画笔约 0.8 EV 防饱和，线性 3.35 EV），线性每轮撤销回初始态。视口、样片、帧数、
每轮约 2 秒的拖动节奏与观测口径未变；性能三项仍按同一口径前后对照。

## 2. FIX02-01 大图拖动的可见反馈与真实出帧

| 指标 | 基线（画笔／线性） | 修复后（画笔／线性） | 门槛 | 判定 |
|---|---|---|---|---|
| 覆盖反馈 p95 | 228 / 286 ms | **1 / 1 ms** | ≤50 ms | pass |
| 松手→确认帧 p95 | 233 / 270 ms | **220 / 249 ms** | ≤500 ms | pass |
| 松手前实际照片绘制帧 | ≥2 / ≥2 | ≥2 / ≥2 | ≥2 | pass |
| 固定照片区 RGBA 变化 | 部分 | **画笔 5/5、线性 5/5** | 每次手势 | pass |

数值来自 `baseline-analysis.json`、`analysis.json` 与两份 trace。覆盖反馈按「该批最早有效输入→
覆盖层实际绘制」计，使用 WebView 收到输入的时刻，不用 CGEvent 投递时标；分组 nearest-rank p95
（5 次取升序第 5 项）。缺帧计失败，没有踢样。每轮固定照片区摘要：画笔 3 种、线性 7 种，
均落在真实候选帧上。

**另一视图**：`view100-trace.jsonl`／`view100-report.json`，100% 视图下画笔出界重入，
28 个有效输入对应 28 个候选绘制帧、仅一次确认、0 错误；整笔不丢末值。

**实现偏差（已实测取证）**：设计 D2 指定 `requestAnimationFrame` 合并覆盖重画；真机发现 WKWebView
的 rAF 与慢合成帧同步，覆盖反馈仍为 215 ms。改为微任务合并（同一轮事件只重画一次），实测降到
1 ms。定位反馈仍与照片成像分离，不改变确认成像。

## 3. FIX02-02 末笔完整且只确认一次

- `node --test apps/desktop/src/patch_queue.test.js`：**8/8 pass**，含本次新增两条：慢预览在途时
  松手／取消立刻打断等待，且恰一次确认或不确认。
- 既有四条审查用例（在途替换、预览期间新输入、末值冲刷、取消作废）保持通过：补丁／预览各一在途、
  一可替换待办，确认只在末候选成功入账后发生。
- 真 GUI trace：每轮 9–11 个有效输入产生 9–10 个候选接纳与对应出帧，没有队列堆积或只画覆盖层。
- 100% 视图出界重入后 28 个输入对应 28 帧、仅一次确认；随后撤销／重做各产生一次确认修订
  （r1→r2→r3）且 0 错误。该笔参数为零，画面摘要本就不变，故用修订号而非摘要判定。

## 4. FIX02-03 上下文过期不落档、不回绘

- 服务侧 `gesture::tests::context_invalidation_rejects_late_apply_and_gives_controlled_commit` **pass**：
  失效后 apply 被拒、commit 受控回执、新手势可提交。
- `exit_export_injection::local_regions_reject_and_cancel_without_leasing` **pass**：预算拒绝与取消
  不留租约。
- 前端身份门禁未改：`sendBatch` 的 `contextAtSend` 守卫、`frameRejection` 的源／视图／编辑／构图／
  序号判定、`commitGesture` 的自有手势结算全部保留；新增的 `waitForSettle` 由 finish/discard 唤醒，
  不按手势清别人的完成标志。
- 「旧回执晚于新手势」沿用 C07 的服务侧负例与 `frameRejection` 纯函数判据；本 Change 的调度
  交错由 patch queue 用例覆盖（旧等待不释放新手势的完成标志）。

## 5. FIX02-04 后台导出期间的局部编辑（真机）

脚本 `~/Developer/tools/uiauto/fix02_export_gui.py`，证据 `artifacts/fix02-verification/export/`
（`ref.png`／`overlap.png`／`new.png`／`trace.jsonl`／`report.json`）：

- 同一 20 MP JPEG、同一 Release：先建带非零参数的画笔选区并导出 `ref.png`（接纳时确认快照）；
  再次发起导出，在原生面板确认后立刻做一次画笔拖动并松手确认；最后导出 `new.png`。
- **接纳快照未被偷换**：`overlap.png` 与 `ref.png` 在固定区（图中央 16% 区域）逐通道 RGBA8
  比较 **diff=0 / max=0**。
- **新确认生效**：`new.png` 与 `ref.png` 同区域 **diff=44947 / max=61**。
- **出帧落在执行区间**：重叠手势在导出开始后立即起步（trace 20.75 s），松手前绘制 **10 个**
  候选中间帧（20.96–22.87 s），松手 22.875 s，确认帧 23.091 s，松手→确认 **216 ms**（<1 s）。
- 三次导出日志均 `status=done`，无预算拒绝或旧帧回盖。
- `composition_pixels::radial_and_brush_regions_match_full_output_and_bypass_when_disabled` 与
  `exit_export_injection::local_regions_reject_and_cancel_without_leasing` 均 **pass**。
- 一在途一可替换待办的槽由前端 `previewInFlight`／`previewQueued` 持有：Tauri 同步命令模型下
  服务无法主动把待办提升为在途，Queue 路径不可达；该等价性由 patch queue 的 8 条用例约束。

## 6. 门禁

`./scripts/check.sh`：**all gates: ok**（cargo fmt、clippy -D warnings、cargo test、仓库洁净度；
node 测试 75/75 pass）。

## 7. 剩余限制

- FIX02-03 的「旧回执晚于新手势」端到端 GUI 交错未单独新增，沿用服务侧负例与前端身份门禁用例；
  撤销／重做的整笔等价性由 C07 的 `edit_session` 既有用例覆盖。
- 性能数值受同机负载影响，取事前约定的 5 次与 nearest-rank p95；只报告应用内单调时钟时标，
  不称屏幕扫描延迟。
- 修复未增加低清替代路径，成像算法与导出快照语义未改。
