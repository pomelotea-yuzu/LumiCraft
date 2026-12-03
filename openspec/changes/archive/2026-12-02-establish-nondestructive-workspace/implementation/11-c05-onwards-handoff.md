# 11 · 交给 C05/C06/C07/C09/C10/C11 的接口与边界

日期：2026-12-03。来源：C04 实施与验收（本目录 01–10）。这份文档是**交接面**，
不是新决策：已定方向仍以 `docs/knowledge/decisions.md` 与两份主规范为准
（`openspec/specs/macos-image-pipeline/spec.md`、
`openspec/specs/nondestructive-workspace/spec.md`）。

## 0. 一句话边界

C04 交付的是"**一张照片**能编辑、能存、能接续、能出一张成片"的完整闭环与全部标识约定。
后续任何 change 复用这些标识，**不得另起一套**预览、保存或输出机制
（`docs/engineering/2026-11-30-macos-launch-change-plan.md` §拆分原则）。

## 1. 参数（稳定 key 与作用域）

| 项 | 值 | 出处 |
| --- | --- | --- |
| 文档 schema | `DOCUMENT_SCHEMA_VERSION = 1` | `crates/lumicraft-core/src/document.rs:23` |
| 全局参数 key | `exposure.ev`、`color.temperature`、`color.tint`（`C03_KEYS`） | `crates/lumicraft-core/src/param.rs:239` |
| 局部参数 key | `exposure.ev`（唯一，作用域 `Local`） | `document.rs:29` `LOCAL_PARAM_KEYS` |
| 作用域枚举 | `ParamScope::{Global, Composition, Local}`，`accepts(key)` 做准入 | `document.rs:34` |
| 规格来源 | `ParamSpec{key,ty,unit,min,max,default,…}`，GUI 与 MCP schema 都从 `spec_for_str()` 生成 | `param.rs:166/285` |
| 语义变更出口 | **key 名发布后不改名**；语义变化改 `ImageVersions.engine` | AGENTS.md 红线 + `plan.rs:50` |

给 C05：**新增滑块 = 新增 key + `ParamSpec` + 作用域**，不要复用 `exposure.ev` 承载别的含义，
也不要把圆盘联动做成前端各自换算——圆盘与滑块的换算必须回到同一份 `ParamSpec`。
给 C06：曲线／HSL 属 `Global` 或新作用域，但一旦进文档就必须进 `canonical_parts()`
（存档内容身份），否则重开不会被核对。
给 C07：局部参数的作用域已经是 `Local`；多局部工具需要新的"局部实例"结构，
**不能**再往单个 `gradient` 字段上叠（见 §3）。

## 2. 修订、账本与文档（给 C05 的"单次拖动撤销"）

- 对外 API：`begin_gesture() → GestureToken`、`draft_apply(token,…)`、`draft_commit(token)`、
  `draft_cancel(token)`、`commit()`、`undo()`、`redo()`、`revision()`、`document()`、
  `draft_document()`、`undo_depth()`、`redo_depth()`（`crates/lumicraft-service/src/lib.rs:381-592`）。
- 标识规则（[03 编辑账本实现](03-edit-ledger-implementation.md)）：
  修订由**双重标识**管理——修订号（单调递增）+ 内容身份（`EditDocument::content_key()`）。
  同值重复提交不产生修订；撤销／重做各自**产生新修订**；撤销后新提交清空 redo 栈。
- 打开照片即建立确认基线，**不**创建撤销项、**不**写默认档。
- 存档只在"确认修订"变化时排队；草稿永不入库（`observation.rs::draft_is_previewable_but_never_reaches_the_archive`）。

给 C05 的现成结论：一次拖动一个修订这件事已经被 W02 用真鼠标拖动钉住
（`continuous_drag_single_undo`），扩到 14 个滑块时**沿用同一手势通道**即可，
不要为每个控件另开提交路径。多控件并发（圆盘 + 滑块同时动）需要先定义"同一手势"的边界，
这是 C05 的设计题，不是 C04 的遗留缺陷。

## 3. 坐标系与成像描述（给 C06/C07）

- 一切几何落在**方向校正后的未裁剪源网格**上；整数半开区间 `CropRect{x,y,w,h}`（`right()`/`bottom()`），
  渐变端点 `LinearGradient{from,to}` 用源像素坐标，权重 `weight_at_pixel()` 在像素中心投影并截断到 [0,1]。
- **裁剪不平移渐变**：裁掉一部分再扩大，新露出区域仍按原源坐标算权重（`composition_pixels::crop_and_gradient_survive_save_reopen_without_endpoint_drift`，GUI 侧 W05）。
- 前端映射的唯一入口是 `apps/desktop/src/region.js`：`previewTarget()`（适窗出帧按画布而非源尺寸）、
  DPR 1/2 逆映射、裁剪取整（起点向下、终点向上）、`viewport_to_source`；
  对应 17 条 `node:test` 回归（`region.test.js`）。新工具要在同一文件里加映射函数，别在 `production.js` 里就地换算。
- 执行顺序固定为「源解释与全局调整 → 局部调整 → 裁剪 → 取样与输出」，预览与导出共用同一份有序 op 列表
  （AGENTS.md 红线；像素级证据 `composition_pixels` 逐通道误差 0）。
- `Observation::{After, Before, CropView}` 是"同一构图换显示"的唯一手段（前后对比、裁剪工具预览），
  C06 的画布构图工具请复用 `CropView`，不要新写一条只给前端看的渲染路径。
- 身份：`ImagingSnapshot::imaging_id()`（与目标无关）与 `plan_id`（含执行目标）。
  单改裁剪或有效渐变会改变成像身份，但不改 RAW 显影缓存身份（`v16b_crop_and_local_change_identity_not_the_develop_cache`）。

给 C07 的硬约束：C04 只有**一条**渐变（`EditDocument.gradient: Option<LinearGradient>`）。
扩成多局部实例时，文档结构要升 `schema` 并提供迁移读回（旧 v1 档必须仍可读），
且局部作用域的 key 仍走 `ParamScope::Local`，避免与全局 `exposure.ev` 混淆。

## 4. 存档记录（给 C09/C10）

- SQLite（`rusqlite` bundled，MIT/Apache 兼容），`PRAGMA user_version = ARCHIVE_USER_VERSION = 1`；
  表 `photo_edit(photo_id, source_path BLOB, source_sha256, revision, document_schema, image_versions, document, updated_at)`，
  唯一索引 `(source_path, source_sha256)`（`archive.rs:651`）。
- 命中条件必须是**路径 + 内容身份**双匹配；同尺寸同 mtime 的替换内容不得命中（W04 实测）。
- 不兼容（`document_schema`／`image_versions` 不认识）与损坏**明确报错且不覆盖**：
  坏记录行数保持 `1 → 1`（`corrupt_unknown_schema_and_versions_are_preserved_not_overwritten` + GUI W04）。
- 每应用数据目录**至多一个可写工作区**：`workspace.lock` 进程级 flock；第二个进程报 `busy` 且不改库字节；
  持锁方退出后可重开（`archive_crash::second_process_is_refused_without_touching_the_database`）。
- 原片始终只读；进出流程前后 SHA-256 一致（W01）。

给 C09：多照片工作区请**按 photo_id 复用同一张表**（键已经是 per-photo），
切图的状态隔离由 `switching_photos_keeps_states_isolated` 钉住；坏文件不阻塞其它照片这件事
在单图侧已有 `v02_failed_open_does_not_block_next_open` 可沿用其判定形状。
给 C10：预设／同步落地的对象是 `EditDocument` 的**作用域子集**——"只同步对比度与自然饱和度、
不动曝光／白平衡／构图／局部"要求按 `ParamScope` 过滤后再合成新文档，
因此补丁必须表达为 key 集合而不是整份文档；存档列不需要新增。

## 5. 任务快照与调度（给 C11）

- 预览任务 `PreviewTask` 绑定：源身份、视图代次（`render_generation`/`view_generation`）、
  `ViewportSignature`、编辑代次、请求序号 `seq`。过期请求必须在**改动上下文或替换待办之前**被拒绝
  （`preview::one_in_flight_one_replacable_pending`、`old_token_cannot_displace_the_running_task`、
  `lib.rs::stale_viewport_and_edit_generation_are_refused`）。
- 导出：服务侧 `ExportSpec{ snapshot, format, target }`（`crates/lumicraft-service/src/export.rs:40`）
  与壳侧 `ExportReq{ output_name, format, session, target_path }`（`apps/desktop/src-tauri/src/production.rs:118`）。
  接纳时冻结已确认修订与源引用（任务里另存 `SourceRef` 与入场 `plan_id`），不读草稿；
  执行前按 C03 重验源内容；目标必须绝对路径且格式匹配；
  **指向原片的别名在接纳点即拒**（`target_is_source`，本 change 把 C03 的发布阶段拒绝提前）；
  已存在目标不覆盖（`Staged::stage/publish` 硬链式不覆盖 + `OutcomeJournal`）。
- 取消句柄：`export_cancel_handle()` / `cancel_export(id)`；发布后取消返回 `too-late` 且保留成片
  （`v20_late_cancel_keeps_published_bytes`）。
- 会话令牌：GUI 的导出请求带 `session` 令牌，切图后旧令牌必须被拒（`production.rs` 的
  `req.session != identity` 分支 + `frames_from_a_replaced_session_cannot_paint_the_new_photo`）。

给 C11：批量队列请在**同一接纳语义**上串行起步（架构稿 §导出已定），
每张的 `snapshot`/`session` 在接纳时各自固定，重试引用原快照而不是最新编辑；
"失败项找回重试"直接复用 `retry_save`/任务快照的形状，不要引入"实时 UI 重算"。

## 6. 退出与保存状态（给所有带界面的 change）

- 权威拦截在 **Rust**：`on_window_event` 收到 `CloseRequested` 时 `prevent_close()`，
  前端只负责呈现；前端 `beforeunload` 已删除（`07-window-close-and-leave-authority.md`）。
- 状态机：`SaveState::{Detached, Saved, Unsaved, Saving, Failed}`、
  `LeaveStatus::{Free, Waiting, Blocked, NoSession}`；
  `request_leave()` / `cancel_leave()` / `give_up_and_leave()` / `retry_save()` / `leave_frozen()` / `close_archive()`。
  轮询入口 `prod_leave_poll`（纯函数 `leave_poll_json`，"脏即绝不 Free"）。
- 三条不可回退的判定（回归已钉）：无档/无编辑直接放行（`detached_session_never_traps_the_user_on_leave`）；
  放弃后重试仍能把未落库的修订重新排队（`retry_after_give_up_requeues_the_unsaved_revision`）；
  已提交事务不因放弃回滚（`killed_after_commit_recovers_the_committed_revision`）。

## 7. 观测面与已知缺口（C05/C06 请一并处理）

- 观测入口：`cache_stats()`、`budget_snapshot()`、`trace_summary()`，GUI 侧经 `prod_diagnostics`
  并**落 `production.jsonl`**（事件 `diag`）；`MEMORY_BOUNDARY` / `IPC_BOUNDARY` 两段声明随快照输出。
- 实测基线（C04，NEF 5568×3712）：work 租约 330,694,656 B（315.4 MiB）、source 24,238,625 B、
  peakFrame 12,226,560 B、导出重叠期 encode 峰值 25,527,654 B 且落定后归零、
  全程 `rejects=0`、`cache.bytes` 与 work 租约相等、峰值 RSS 2.23GB / p95 2.16GB。
- **缺口 1**：`BudgetKind::IpcCopy` 在生产链路上从未被申请（实测恒 0）。视口帧确实走二进制 IPC，
  所以这是记账缺位而非"没有拷贝"。补记账或明确删除该 kind，二选一，别留着当装饰。
- **缺口 2**：内存归属只到"主进程 + WebContent 两列 RSS"，平台解码器（CIRAWFilter）与 IOSurface
  不可归属；`memoryScope` 字段已声明这一点。C05 若加并发重任务，需要先把归属拆细再谈上限。
- **缺口 3**：画面呈现时间没有测量手段（非屏幕呈现时钟，见 10 §3 与 W07 口径）。
  发布性能基线留给 C12，C04 数字**不是**发布指标。

## 8. 真 GUI 自动化资产（不在仓库内）

`~/Developer/tools/uiauto/`：`axlib.py`（ctypes 直调 AX + CGEvent）、`c04gui.py`（launch／enter_production／
open_photo／save_via_panel／quit_cleanly／滑杆两点标定／`drag_center` 画布拖动／截屏）与
`c04_w01…w05.py`、`c04_w07{,b,c}.py`。按用户约定不入库；证据产物落 `artifacts/c04-verification/`（同样不入库）。
踩过的坑已写进 `10-c04-verification.md` §4（`LeftMouseDragged`、WebKit 不映射 `disabled`、
NSSavePanel 名称栏不吃程序化路径、`AXIncrement` 每步一个修订、CGEvent 不要 `CFRelease`），
后续 change 直接复用这套 harness 可省下同样的排查。
