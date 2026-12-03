# 06 · 桌面生产入口接入编辑、存档与观察配方（任务 2.2）

日期：2026-12-03。状态：**接线完成，服务侧契约与坐标数学已取证；真 GUI 交互属 2.3／3.x**。

## 1. 新增的壳层命令（`apps/desktop/src-tauri/src/production.rs`）

| 命令 | 作用 | 失败口径 |
| --- | --- | --- |
| `prod_gesture_begin` | 返回 `{session, gesture}` 令牌；冻结中直接拒 | `service.stale.frozen` |
| `prod_gesture_apply(token, patches)` | 整批补丁进草稿，回候选文档 + `renderGeneration` | `service.stale.gesture`／`service.document.*` |
| `prod_gesture_commit(token)` | 确认一次手势，回 `outcome/revision/imagingId/document/save` | 同上 |
| `prod_gesture_cancel(token)` | 丢弃草稿、令牌失效 | 迟到确认被拒 |
| `prod_undo` / `prod_redo` | 新修订 + 历史深度 + 保存状态 | `service.history.empty` |
| `prod_edit_status` | 修订、保存四态、历史、查档结论、dirty | — |
| `prod_document` | 当前文档（回显） | — |
| `prod_save_retry` | 失败重试同一版 | `service.archive.*` |
| `prod_leave_request` / `prod_leave_cancel` / `prod_leave_give_up` | 离页三态：`free`／`waiting`／`blocked` | — |
| `prod_compare_enter` / `prod_compare_exit` | 进「前」取消草稿并禁编辑 | `service.stale.gesture` |

线上补丁形态（`PatchReq`）：`{kind:"global",key,value}`／`{kind:"crop",x,y,width,height}` 或
`{kind:"crop",clear:true}`／`{kind:"gradient",start:{x,y},end:{x,y},exposure}` 或 `{kind:"gradient",clear:true}`。
非有限值与缺字段在壳层就拒（`service.fault.*`），不进账本。

**存档接入点**：`setup` 阶段取 `app.path().app_data_dir()`，首次 `prod_open` 时接
`<app_data>/workspace`。拿不到锁（第二个进程）不影响这一张图的编辑与导出，只是不持久化，
`archive.kind` 会回 `detached`。

## 2. 前端（`production.js` + `production.html` + `region.js`）

接入项：选图、适窗／100% 切换与触控板平移、**前后对比**、**裁剪**（整图工具视图里拖框、
"全图"清除）、**单一线性渐变**（两点拖拽、可重调、清除）、**全局曝光／色温／色调**、
**局部曝光**（无渐变时禁用）、撤销／重做、保存状态角标、PNG／JPEG 输出与取消。

两条不变量在代码里被结构性地保证：

1. **一次拖动＝一个修订**：滑杆与画布共用 `ensureGesture → applyPatches → commitGesture`，
   `input`／`pointermove` 只写草稿，`change`／`pointerup` 才确认；`pointercancel` 整笔作废。
2. **导出只读已确认修订**：导出前若存在活跃草稿先落一次确认，且点击时记录的
   `sourceId` 在提交前复核，会话已变则直接拒绝（迟到动作不得替另一张图接纳）。

坐标换算全部落在 `region.js` 的纯函数里（浏览器与 `node:test` 共用）：
`composedSize`、`frameMapping`、`pointerToComposed`、`composedToSource`、`cropFromPoints`、
`gradientUsable`、`gradientWeight`。要点：

- 映射基准是**实际交付的帧**（`meta.width/height` 与居中偏移）与**实测 backing 比例**，
  不是再算一遍缩放；100% 时网格是那块裁片（否则 scale 会被算成"裁片/整图"而错位）；
- 裁剪取整起点向下、终点向上，越界夹回源边界，`< minSize` 视为误点返回 `null`；
- 渐变端点始终存源坐标：`cropview` 下 `crop` 视为 `null`，其它视图扣裁剪原点，
  所以"先设渐变再改裁剪"不会把端点拖走。

## 3. 证据

```
$ ./scripts/check.sh
hygiene: ok / fmt: ok / clippy --workspace --all-targets -D warnings: ok
cargo test --workspace: ok
node tests: ok — region.test.js 14 passed / 0 failed
all gates: ok

lumicraft-core 83 | lumicraft-io 97(3 ignored) | lumicraft-service 61
matrix_e2e 12(1 ignored) | composition_pixels 5 | edit_session 8 | archive_crash 3 | observation 6
desktop-proto 6
```

### 3.1 观察配方（`tests/observation.rs`，6 条）

| 测试 | 断言 |
| --- | --- |
| `before_keeps_composition_and_writes_nothing` | 「前」与「后」交付**同一尺寸**（裁剪保留）而画面不同；文档、修订、撤销深度都不变 |
| `compare_freezes_edits_and_resume_restores_them` | 进「前」取消活跃草稿并禁止新手势，旧令牌一并作废；退出后恢复编辑且修订不回填 |
| `crop_tool_view_shows_uncropped_frame_with_effects_applied` | 整图工具视图交付未裁剪全图（尺寸=源），但仍带当前全局与局部效果（与原始像素不同） |
| `observation_never_changes_export_content` | 在「前」与工具视图之间来回切之后，导出成片尺寸仍是裁剪尺寸，且与 After 视图**逐通道误差 0** |
| `draft_frames_are_invalidated_by_the_next_state_change` | 草稿预览推进 `renderGeneration`；提交后那张在途草稿帧被丢弃，不再上画布 |
| `cancelled_draft_leaves_no_archive_record` | 取消草稿后存档 0 条记录、状态 `Saved{revision:0}` |

### 3.2 坐标数学（`region.test.js`，14 条）

覆盖 DPR 1/2、适窗留白、100% 平移 origin、裁剪四角落在边界、反向拖拽同矩形、
越界夹回、退化与 `NaN`/`Infinity` 拒绝、渐变端点判据与权重（含对角投影）。
关键值都是手算可核对的：如 `canvas 800×600 / 帧 800×400 / 网格 2000×1000 / backing 2`
时 CSS `(100,150)` → 成片 `(500,500)`。

## 4. 本节点**没有**验的东西（不得当作通过）

- 真 GUI 里的指针交互（拖框、拖端点、滑杆一次撤销）、退出确认弹窗的实际拦截、
  预算拒绝与注入旧帧在界面上的呈现 —— 这些需要 Release 真 GUI 与 AX 自动化，属 2.3／3.1。
- `beforeunload` 目前只是"问一次"（best-effort）：Tauri 的窗口关闭事件拦截与
  "留在当前页"的权威处理放在 2.3 做，本节点不声称已贯通。
- 换图/退出时"旧回执不得放行"的界面态只做了服务层断言（见 04 文档的队列测试），
  GUI 侧的证据同样属于 2.3。
