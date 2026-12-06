# FIX04 · 设计与搬迁清单

## D1 · 正式页面保留协调，两个控制器各自持有专属状态

| 目标模块（`apps/desktop/src/`） | 搬入 | 窄接口与留置 |
|---|---|---|
| `style_controller.js` | `refreshPresets`／`renderQuickPresets`、模式切换、全览开关和代次、`IntersectionObserver` 与 `styleThumbs`、`trialTicket`／`startTrial`／换项／取消／应用试用的 UI 部分。状态只在控制器：模式、预设目录、全览与缩略图、意图／请求号／令牌／pending。 | 当前源与激活／上下文／修订由 `readEditorContext()` 即时读；通过 `openItemDialog`／`c10Candidates`（继续供保存预设、同步和试用共用）、`publishViewport`、`requestPreview`、状态反馈及确认回执回调接页面。`revision`／`editGeneration` 的写入仍由页面负责，保持原写入、反馈、刷新状态／面板／预览顺序；保存预设成功只从公开口刷新目录。 |
| `export_controller.js` | 导出面板打开、重算和取消、选址后校验、提交、停止／重试、`exportTaskState`、`renderBatchResult`、两个导出事件的监听。`pendingExport`／`currentBatch` 只在控制器。 | `readExportContext()` 提供激活、会话令牌、路径、修订及导出所需的组／当前／选中投影，不传可写页面 `state`。复用 `export_ui.js`；按原捕获边界重验选址，事件与停止／重试后的查询继续刷新具体批次，**没有周期轮询**。换图清提示，不清批次或取消任务；C11「当前」与「所选／整组」均提交 `prod_export_begin`，旧单张 IPC 仍保留。 |

[生产页](../../../apps/desktop/src/production.html#L816)仍从 `production.js` 原生加载 ESM；模块导入无注册或 IPC 副作用，由页面显式装配。在原交接位置集中调用注册方法，比较同目标监听顺序，尤其是工具／对比／离页的原处理与试用失效、导出按钮与 Tauri 事件；监听在 `prod_boot_hint` 及自动开图前各绑一次。`adoptOpenInfo` 继续在公布新会话字段之前关全览／清试用，主入口保留 `setBlank`、`setTool`、开图／组图、保存与离页、视口／画布／手势编排。后几部分共同维护激活、编辑代次和视口，不在本轮复制它们的状态或抽出半套事务。

## D2 · 唯一行为例外：试用开始回执归属

先在未搬迁的代码上做定向修正、留与搬迁分开的差异和证据；再移动。发送 `prod_preset_trial` 前仍推进意图、记录已捕获激活／上下文／基修订及本地请求号，取消仍按原绑定发更高意图，两者的 IPC 请求不变。回包时，只有本地请求号和意图仍属当前请求，且当前激活／编辑上下文／基修订仍与出站票一致，才检查 `ackMatches` 并安装成功令牌、反馈和请求预览。`finally` 只能清自己仍拥有的在途状态；不能替更新的试用收尾。无 token 取消以及切图清理均使旧请求号失效。以[基线复现](baseline.md)区分「服务已返回成功但交付给页面较晚」和「服务拒绝旧试用」；后者不是前者的证据。更广的 Apply 成功或旧错误提示落点不借此改动。采用受控 promise 验顺序，不靠固定延时，也不只测纯 `ackMatches`。

## D3 · Tauri 命令与专属 wire 同组

目标均在 `apps/desktop/src-tauri/src/production/`，入口 `production.rs` 仍是公共接线；所列精确组之外的命令不移动。

| 子模块 | 命令范围 | 同迁或保留的辅助 |
|---|---|---|
| `workspace.rs` | `prod_open`、三个 `prod_workspace_*` | `open_json` 随组。 |
| `presets.rs` | `prod_preset_*`、三个 `prod_sync_*` | `Preset*Req`、试用和同步回执组装随组；`prod_panel_specs`、共享文档／保存序列化不动。 |
| `preview.rs` | `prod_compose`、`prod_geometry`、`prod_viewport_publish`、`prod_preview` | `ComposeReq`、构图 wire／求解辅助、`WireViewport`、`PublishViewReq`、`PreviewReq` 随组。 |
| `export.rs` | 六个 `prod_export`／`prod_cancel_export`／`prod_export_*` 入口 | `ExportReq`、目标解析与会话核对随组；不改 FIX03 执行。 |
| `edit.rs` | `prod_set_params`、`prod_commit`、`prod_gesture_*`、`prod_undo`／`prod_redo`、`prod_edit_context_bump`／`prod_edit_status` | 参数、手势、补丁 wire 与翻译器随组。`ProdState`、`freeze_json`、共享 JSON、日志、boot、诊断、存档／离页及 `on_window_event` 留根。 |

[crate 根的 `generate_handler!`](../../../apps/desktop/src-tauri/src/lib.rs#L556)按原表位直接引用所属子模块路径（基线 55 个生产命令；五组共移 40 个，15 个留根），确保函数及 Tauri 生成的名称宏／wrapper 可见，不转发或重复注册。冻结注册条目逐项顺序、命令属性、serde 字段/默认值、事件/回执、后台 `spawn` 位置及预览二进制 `Response`；类型和可见范围只作编译所需调整。测试所需的私有辅助从所属模块作测试内受限导入；不要为了搬迁把 Rust 内部 helper 公开。

## D4 · Service：移动编排，不移动状态所有权

- **`session_flow.rs`**：搬 `open`、`prepare_source`、`prepare`、`accept`、`open_group` 及其 inner、`activate_photo` 及其 inner、`begin_switch`、`drain_ordinary_writes`、`group_wire`、激活和组图查询／缩略图、`restore_ledger`、`open_info`；私有 `PreparedOpen`／`state_persisted` 可随组，保留 `PreparedSource`、`Session`、`OpenInfo` 的既有路径／可见性（`sync.rs`、`batch_export.rs` 仍复用准备入口）。开单图不改走组切换门；开组／切图依旧排空普通写入。`accept` 持原 `state` 锁换激活并失效分析，解锁后按原次序重置试用、预览并接续保存，不能顺手改成一次新事务。
- **`preview_flow.rs`**：搬 `publish_viewport`、`bump_view_generation`／`set_view_generation`、`composition`、`prepare_preview_inputs`、`request_preview*`、`execute_preview`／`complete_preview`、`encode_frame`；`PreviewGate`／`PreviewTask`、`PublishedView` 的现有定义和路径不动。保留慢绑定锁外核验、当前视口/构图拒绝边界、锁外执行、完成时分析代次核对及跨帧／IPC 的租约寿命。账本联动 `sync_preview_generations`、试验分析入口、`observed_document`、`render`、`working_for`、`lease_source_scratch`、`ServiceState`、`EditorService` 原地共享，不把它们复制进两个新模块。

Rust 只加私有子模块与同一 `impl EditorService`，不另建状态或扩大对外可见性；`sync.rs` 原就调用 `begin_switch`，搬进兄弟模块后只用 `pub(super)` 保留原 crate 内调用范围；大块函数按原体迁移、保留 trace、错误码、锁/RAII 作用域。若需要改变锁边界、缓存或账本/保存的写点，这是超范围，不当作机械移动。

## D5 · 只移七个尾部测试块，保留测试身份

- core：`exec.rs`、`plan.rs`、`document.rs` → 各自 `模块/tests.rs`。
- service：`lib.rs` → `src/tests.rs`，`gesture.rs`、`archive.rs` → 各自 `模块/tests.rs`。
- Tauri：`production.rs` → `production/tests.rs`。对移走的助手只换测试内导入路径，不改测试断言。

保留原 `#[cfg(test)] mod tests;` 层级、`ignore` 和 lint 属性。没有新测试层级或把这些单测挪到集成测试，不拆 core 成像实现。除已点名的移动和新增定点用例，不做其他测试扫尾。

## D6 · 正式桌面冒烟使用独立构建和数据域

[C07 交接](../archive/2026-12-04-deliver-local-adjustments/HANDOFF.md#3-接手必读的事实)记录了构建可能嵌进旧前端资源。冒烟用空的独立 `CARGO_TARGET_DIR` 执行 `cargo build --release -p lumicraft-desktop-proto --features tauri/custom-protocol`（只用 Release profile 不能证明 Tauri 非 dev），以临时 `TAURI_CONFIG` 覆盖专用 bundle identifier，仅隔离该次 GUI 构建的 `app_data_dir`，不改产品配置；确认启动诊断实际指向测试根后才布置合成夹具，记录包含 `tauri/custom-protocol` 的构建命令、产物路径、提交、二进制摘要和测试根。用 `LUMICRAFT_AUTOOPEN` 走与面板相同开图入口，空白启动另跑一次。确认正式页已装配新 ESM（检查嵌入资源／WebView 加载路径，并点通受迁移功能），不能用旧二进制或 `node import` 顶替。现有 UI02/C11 AX 走查只复用其交互步骤；旧脚本硬编码正常数据域或历史输出目录，不原样运行。真正原生选址和混合组出片不是本次承诺；若真实桌面冒烟不可运行，标受阻，不以受控事件替代。
