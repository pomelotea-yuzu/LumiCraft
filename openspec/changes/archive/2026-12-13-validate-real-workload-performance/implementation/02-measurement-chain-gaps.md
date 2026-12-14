# 02 · T02 只观测测量链：现有端点与缺口（静态评估）

日期：2026-12-13。基线 `9b48e3a`。本节是**源码静态核对**，不含实机短轨迹；短轨迹须在正式 Release 与隔离目录就绪后按 D3 跑一次，核对 IPC 能推进、票据与窗口可配对、计分可复算。

## 现有可用端点

| 用途 | 落点 | 能提供什么 | 不足（对应设计条目） |
| --- | --- | --- | --- |
| 分段耗时 | `crates/lumicraft-service/src/trace.rs::TraceLog` | 带 `source_id/seq/task_id` 的阶段耗时（`open/decode/raw_develop/execute/output/encode/publish/cache/ipc/draw`），4096 有界 | 只有耗时 micros 与阶段差，**无绝对单调起止**；跨进程只按身份关联（D3）。不能直接当 p95 或端到端。 |
| 账本事件 | `crates/lumicraft-service/src/ledger.rs::LedgerLog` | `seq` 单调可检缺段、`usedAfter/peakAfter/generation/code`、`Reserve/ReserveFail/Wait` | `peak_after` 是**累计高水位**，非逐轮峰值；事件不含时刻；须按轮起止游标与期初余额用 `usedAfter` 重算（D3/R07）。 |
| 前端绘制 | `apps/desktop/src/production.js:1901–1989` | `tSent/tBytes/tDrawn`（`performance.now()`）、`putImageData` 后 `recordFrontend("draw", …, "putImageData")` | `tDrawn` 在绘制后还经状态更新/覆盖绘制；`draw` 上报 FIX02 取证与固定区回读之后（R04）。需把「原始末输入/松手」和「`putImageData` 成功返回」做成绝对端点并按票配对。 |
| 帧隔离诊断 | `production.js` + `production.rs::prod_frame_quarantine` | 帧被隔离的事件与 `fmt/trace` | 隔离门会改变被测负载，只用于负例，不作计分。 |
| C32 等待链 | `production.rs::prod_c32_contention_trace`（`LUMICRAFT_C32_TRACE=1`） | 三类准入与等待链账本事件 | **会主动制造争用**，正式计分不得启用；仅受控取证。 |
| 导出批事件 | `apps/desktop/src-tauri/src/production/export.rs:212–274` | `export_batch` / `batch` 事件（接纳、`status`、`published/failed/not_run`） | 是**整批**接纳与终态；`Running` 先于真实执行、`done` 不等于逐项发布（R02）。缺逐项实际发布时刻与尝试号。 |

## 需补齐（T02 范围，只观测，不改成像语义）

1. **绝对事件端点（JS 钟）— 已覆盖，无需新增**：FIX02 中央助手 `fix02()` 对每条事件打绝对 `t = performance.now()×1000`（`production.js:923–940`），已记录 `gesture`（发令/begin，`2032`）、`input`（原始输入，`receivedT` 与 `deliveredT` 分开，`2752`）、`finish`（松手 release 与确认 commit 带 revision/generation，`2108/2126`）、`preview`（帧票/按 intent/seq/generation/revision/digest 配对，`1902/1992`）、`draw`（`putImageData` 成功返回 + bytesMs/paintMs，`1972`）。末输入用原始 `input` 事件的 `receivedT`，不用滞后 `draw` 上报。控件就绪由确认 commit 后的 `syncControlsFrom` 时点表达。短轨迹已验证绝对钟与配对（`short-trace/result.json` 的 `fix02_absolute_clock`/`fix02_events_pairable`）。
2. **实际执行区间（Rust 钟）**：批项成像/编码/写入段、人物代理/供应者执行段、交互票执行段，以同一单调钟采开始/结束绑批次、项、尝试、冻结方案修订与目标。两端时钟只按身份关联，不跨钟相减。
3. **逐项发布票据（已实施）**：新增 `c23_observe.rs`（有界、默认关闭，`LUMICRAFT_C23_TRACE=1`），在 `export_drive` 的领取后与 `execute_ticket` 后以**同一 Rust 单调钟**emit `export.claim` / `export.published` / `export.failed`，绑定 batch、item（内容短标识）、attempt、冻结修订与绝对 `t_us`；经 `prod_diagnostics.c23Events` 落 `production.jsonl`。整批 `export_batch` 只作接纳/终态，不代签逐项发布。
   - 测试：`c23_observe` 3 项单测（关闭零发射、单调绝对时刻与身份、短标识无路径）；`c23_observe_batch` 批导接线测试 1 项（claim/published 按 batch/item/attempt/frozen revision 配对、`t_us` 单调、无路径）。全绿。
   - 仍待真实轮核对：首发布从 Rust 请求入口起算并另列接纳/等待、单项用户墙钟（GUI 提交→同批唯一项已发布且界面收到终态）在正式批导取证时量取。
4. **资源采样（进程内账本可重算；逐进程 RSS 已在当前宿主解阻）**：每轮起止账本游标、分项期初余额、连续 `usedAfter` 重算峰值可由现有 `LedgerLog` + `prod_diagnostics` 做。但**本沙箱不允许逐进程内存采样**：`ps` / `top` / `libproc proc_pidinfo(PROC_PIDTASKINFO)` 均被系统拒绝，`vm_stat` 仅系统级不可归属。按 D3/R07 记 `blocked`、缺证，**不写零、不拿系统级或进程累计峰值补签**。**2026-12-13 晚当前宿主 `ps` 可用，已解阻**：`c23_resources.py` 以 200 ms 采样 App 与 WebContent，WebContent 归属规则为「同用户、命令含 `com.apple.WebKit.WebContent`、启动时间落在 App 启动窗（−2 s…+60 s）且唯一」，不唯一则不归属、不写零；拖拽峰值/结束值与排空后 10 s 尾段见 `short-trace/resources/summary.json`。
5. **镜头强度滑杆端点（本次补）**：24MP 散景强度滑杆只在 `change`（松手）提交，没有逐槽输入；在 `lens_controller.js` 的 `change` 回调补 `fix02("target", {label:"虚化强度", value})`（只写受控标签/数值），每轮「拖动→松手」以其 `t` 为端点，其后的首条 confirmed draw 为确认帧。`811cd3b3` 及以前构建无此端点，散景手势 p95 只能在 `22956eaf` 起测。
6. **正式清单与顺序**：用 `prod_export_begin` 的正式清单固定导出照片、确认方案与项目顺序；以 A 的真实批项身份定位窗口，不按点选顺序推定首项。

## 短轨迹验收前置（一次核对，不做第二套基准应用）

- 复用现有 GUI 驱动、生产绘制点与 C32 账本，只补上述端点；在短轨迹里确认：生产 IPC 在分析期间仍能推进；批项/分析/交互各有同身份工作段且能与手势窗配对；逐轮统计可从原始事件复算；不采像素/私人内容、输出有界、不启用扰动诊断。
- 若正式 IPC 串行化或正常负载无进展 → 记产品失败并交 T06，不换假供应者、不服务直调、不加人为延时。
- 本静态评估**不证明** IPC 能推进，也不证明票据可配对；须由短轨迹取证后才能在 T03/T08 计分。
