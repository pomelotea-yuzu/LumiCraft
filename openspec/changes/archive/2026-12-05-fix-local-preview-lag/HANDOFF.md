# FIX02 交接（归档，2026-12-05）

`2026-12-05-fix-local-preview-lag` 已归档。后续局部工具与桌面 UI 从本页和
`implementation/verification.md` 接手；判据与证据状态不因归档改判。

## 1. 交付了什么

- 指针反馈与照片成像解耦：覆盖层用微任务合并重画，不再等补丁／预览的 await 链。
- 预览票改成可等待的 Promise：中间候选保留出帧机会，松手／取消能打断旧预览等待，
  终帧另取新票，不被 `previewQueued` 合并进已过期的在途帧。
- 只观测探针 `prod_fix02_trace` 写独立 `fix02-trace.jsonl`，不参与调度、不改成像。
- C07 的源坐标、整笔撤销、失效隔离、持久化与成片语义未改；服务层与导出快照未动。

## 2. 接手时最容易踩的几点

- **WKWebView 的 rAF 会跟着慢合成帧走**：设计原写 rAF 合并覆盖重画，真机实测反馈仍约 215 ms；
  改成 `queueMicrotask` 才降到 1 ms。别把 rAF 当天然及时。
- **CGEvent 的 `event.timeStamp` 不是 WebView 收到输入的时刻**：两者差约 150–200 ms。
  性能判据必须用 handler 内的 `performance.now()`，投递时标只作诊断。
- **分析脚本按 `gesture/begin` 切轮**，不能按 `finish/release` 切：确认帧在 commit 之后才落盘。
- 辅助功能 `AXSetValue` 设滑杆不触发 WebKit 的 `input`，参数不会入账；取证要真实指针点击。
- 保存面板关闭后主窗口未必聚焦，后续 CGEvent 要先 `AXRaise` 并重算画布矩形。
- 连续导出同名（`lumicraft-rN.png`）会互相覆盖，每轮完成立刻移走。

## 3. 证据状态（如实）

- **pass**：FIX02-01～04。覆盖反馈 p95 228/286 ms → 1/1 ms；确认 p95 → 220/266 ms；
  两工具各 5 轮固定区 RGBA 均变化；真 GUI 导出重叠对照 `diff=0`／新确认 `diff=44947`，
  松手→确认 216 ms。门禁 `./scripts/check.sh` 全绿，node 75/75。
- **沿用既有证据**：FIX02-03 的「旧回执晚于新手势」端到端 GUI 交错未单独新增，用 C07 服务侧
  负例与 `frameRejection` 纯函数；撤销／重做整笔等价性用 C07 `edit_session` 用例。
- 所有时延是应用内单调时钟时标，不称屏幕扫描延迟。

## 4. 建议的下一步

- C09 文件夹工作区或 UI 副线继续。
- 若以后要压低每帧服务执行时间（当前约 200 ms），那是成像管线性能议题，不属于本 Change；
  本修复只保证指针反馈不等成像、末值可靠落档。
