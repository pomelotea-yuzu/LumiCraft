# C32 · 实施摘要 02 · T13/T14 正式构建与真机联跑（2026-12-10）

## T13 · 可追溯正式构建

- 从洁净工作树提交 `83631f3` 构建：`CARGO_TARGET_DIR=artifacts/c32-verification/t13/build-target npm run tauri -- build --bundles app --target aarch64-apple-darwin --ci -- --locked`。
- 产物 `artifacts/c32-verification/t13/LumiCraft.app`，二进制 SHA256 `c6918c7e2784ded3…`；身份、前端源摘要、系统版本与样片摘要登记在 `artifacts/c32-verification/t13/build-identity.json`，构建输出在 `build.log`。
- 不是 C24 正式安装包：未签名公证、未发布；只用于本 Change 的 Release 真机取证。

## T14 · 同一构建上的两轮真机证据

脚本与原始结果只放本机 `artifacts/c32-verification/t14/`，不入库；样片只记匿名摘要。

1. `c32_t14.py` → `gui.json` **28/28**：隔离数据根启动、真实离线单人检测、当前图出片与独立读回、100% 平移、前后比较进入/退出、诊断账本取回（admit/terminal 按身份成对、退租 44 次、无缺段）、实机等待链同身份回读；并用 T12 钩子保留的未核对隔离存档重开，出片面板显示「发布核对：crash.png：待核对」、开放显式核对，核对后意图不变、无 `.settled`、缺失目标未被误发布。`live-diag.json`、`live-ledger.json`、`live-contention-trace.json` 与两张截图为原始证据。
2. `c32_t14_batch.py` → `gui-batch.json` **18/18**：双图组「整组」批导未结束时启动真实离线检测并连续三轮 100% 拖拽；两张 PNG 独立读回，真实候选完成；同一轮账本 `admit` 稳定码同时出现 `interactive`、`analysis`、`delivery`，任务准入与终态成对，404 条事件无缺段；批导轮同样回读等待链。`batch-diag.json`、`batch-ledger.json`、`batch-contention-trace.json`、`batch-three-classes.png` 为原始证据。

## 真机暴露并修复的两处真实缺口

- 出片面板原来只有批次状态刷新后才请求发布核对，遗留未闭环项在没有旧批时不可见。现在打开面板即只读核对一次；新增控制器单测覆盖无旧批路径。
- `display: revert` 在 `[hidden] { display:none !important }` 下仍为隐藏，开发诊断按钮从未出现。现在只在 `LUMICRAFT_DEV=1` 用高优先级显示值露出；诊断快照同时带一段有界任务账本（尾段 1024 条、丢弃计数与缺段标记）。

## C32-01 实机等待链（补齐）

- 上层业务入口各自先于协调层仲裁：交付有 C11 单活批位、分析有唯一在途票、前端预览串行。GUI 手势下 scheduler 层的工作位争用窗口极短、不可稳定取证，因此按 T01 口径在**正式 app 同一进程、同一账本**上，用真实 `EditorService::admit_task` 跑一次受控工作位争用并回读链。
- 命令受 `LUMICRAFT_C32_TRACE=1` 门控，默认路径不可达；不模拟供应者、不改成像／写档、不预留字节（C08 `peak_work` 判据保持通过）。
- `live-contention-trace.json` 与 `batch-contention-trace.json` 两轮一致：waiter `queue→wait→wake→admit→terminal`，holder `queue→admit→terminal`，`waitOrderedBeforeAdmit=true`、`chainComplete=true`、`privateFree=true`、`dropped=0`、无缺段。自动化侧 `waiting_chain_is_recorded_with_one_task_identity` 用真实服务复现同一链。
- 这是工作位争用，不是字节争用；字节级 `reserve`／`wait_reserve` API 已备但不强制进入正式入口，如实保留。

## 如实保留的边界

- 没有重演崩溃、错误矩阵、C31 工具轨迹，也没有跨构建像素对照；这些沿用既有证据。
- T11 超时→后移交→始终不应答腿、旧探针自由文本脱敏、C32-04 短峰／驱逐逐项核对如实保留为规范允许终点，不冒充通过。
- 本轮不改判 C23/C24；不代签首版同包放行。
