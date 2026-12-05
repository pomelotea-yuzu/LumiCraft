# FIX02 · 验证记录

日期：2026-12-05。范围：FIX02-01～04 的可达判据、真 GUI 前后对照与门禁。
证据原件在 `artifacts/fix02-verification/`（不入库）；脚本在
`~/Developer/tools/uiauto/fix02_lag_gui.py` 与 `fix02_analyze.py`。

## 1. 基线与修复的口径

同一台 macOS、同一 Release 二进制构建方式、同一 20 MP JPEG（`DSC_0055.JPG`，5568×3712）、
AX 固定窗口 1000×700（画布 696×602 CSS、DPR 2）、Fit 视图、非零局部强度 3.35。
每工具先建选区，再按固定 25 点／约 2 秒轨迹真实 CGEvent 拖动 5 次。
修复前后都带只观测探针（`prod_fix02_trace`），输入／覆盖／候选／出帧共用一个单调时钟。

基线冻结见 [`T01-baseline.md`](../../../../artifacts/fix02-verification/T01-baseline.md)。
基线冻结后，回放脚本在两轮之间增加了「撤销」以便像素判据可判定；手势内轨迹、视口与样片未变。

## 2. FIX02-01 大图拖动的可见反馈与真实出帧

| 指标 | 基线（画笔／线性） | 修复后（画笔／线性） | 门槛 | 判定 |
|---|---|---|---|---|
| 覆盖反馈 p95 | 228 / 286 ms | **1 / 1 ms** | ≤50 ms | pass |
| 松手→确认帧 p95 | 233 / 270 ms | **220 / 249 ms** | ≤500 ms | pass |
| 松手前实际照片绘制帧 | ≥2 / ≥2 | ≥2 / ≥2 | ≥2 | pass |
| 固定照片区 RGBA 变化 | 部分 | 线性 5/5；画笔 2/5 | 每次手势 | **部分** |

数值来自 `baseline-analysis.json`、`analysis.json` 与两份 trace。覆盖反馈按「该批最早有效输入→
覆盖层实际绘制」计，使用 WebView 收到输入的时刻，不用 CGEvent 投递时标；分组 nearest-rank p95
（5 次取升序第 5 项）。缺帧计失败，没有踢样。

**部分通过的具体原因**：画笔后 3 轮撤销后新建选区未继承非零参数，且轨迹纵向偏移使固定采样区
（画布中央 64×64 设备像素）未被覆盖，摘要相同。候选帧、身份配对与确认链仍成立，线性组 5 轮
摘要均有变化。不把画笔这一项写成 pass。

**实现偏差（已实测取证）**：设计 D2 指定 `requestAnimationFrame` 合并覆盖重画；真机发现 WKWebView
的 rAF 与慢合成帧同步，覆盖反馈仍为 215 ms。改为微任务合并（同一轮事件只重画一次），实测降到
1 ms。定位反馈仍与照片成像分离，不改变确认成像。

## 3. FIX02-02 末笔完整且只确认一次

- `node --test apps/desktop/src/patch_queue.test.js`：**8/8 pass**，含本次新增两条：慢预览在途时
  松手／取消立刻打断等待，且恰一次确认或不确认。
- 既有四条审查用例（在途替换、预览期间新输入、末值冲刷、取消作废）保持通过：补丁／预览各一在途、
  一可替换待办，确认只在末候选成功入账后发生。
- 真 GUI trace：每轮 9–11 个有效输入产生 9–10 个候选接纳与对应出帧，没有队列堆积或只画覆盖层。

## 4. FIX02-03 上下文过期不落档、不回绘

- 服务侧 `gesture::tests::context_invalidation_rejects_late_apply_and_gives_controlled_commit` **pass**：
  失效后 apply 被拒、commit 受控回执、新手势可提交。
- `exit_export_injection::local_regions_reject_and_cancel_without_leasing` **pass**：预算拒绝与取消
  不留租约。
- 前端身份门禁未改：`sendBatch` 的 `contextAtSend` 守卫、`frameRejection` 的源／视图／编辑／构图／
  序号判定、`commitGesture` 的自有手势结算全部保留；新增的 `waitForSettle` 由 finish/discard 唤醒，
  不按手势清别人的完成标志。
- **未新增**「旧回执晚于新手势」的端到端 GUI 交错用例；沿用 C07 的服务侧负例与前端纯函数判据。

## 5. FIX02-04 后台导出期间的局部编辑

- `composition_pixels::radial_and_brush_regions_match_full_output_and_bypass_when_disabled` **pass**：
  同一二进制内全尺寸 PNG 与 100% 裁片逐通道一致，禁用区旁路。
- 本次未改服务层的导出快照、预算租约与成像身份；`prod_preview` 的 Start/Queue 处理保持原样。
  一在途一可替换待办的槽由前端 `previewInFlight`／`previewQueued` 持有：Tauri 同步命令模型下
  服务无法主动把待办提升为在途，因此 Queue 路径不可达；该等价性由 patch queue 的 8 条用例约束。
- **未新增**真机 PNG 执行区间重叠取证；旧／新确认的 100% 参考对照沿用 C07 既有入口与负例。
  不声称 FIX02-04 的完整实机腿已通过。

## 6. 门禁

`./scripts/check.sh`：**all gates: ok**（cargo fmt、clippy -D warnings、cargo test、仓库洁净度；
node 测试 75/75 pass）。

## 7. 剩余限制

- 画笔固定照片区 RGBA 变化只覆盖 2/5 轮（见 §2）；若要补齐，需让撤销后选区继承非零参数并固定
  采样区经过笔迹。
- FIX02-04 的真机重叠取证与 FIX02-03 的端到端晚回包交错未新增，按未测如实保留。
- 所有时延都是应用内单调时钟时标，不称屏幕扫描延迟。
