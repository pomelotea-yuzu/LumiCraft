# 07 · 几何回执与视口协议（T07）

日期：2026-12-04。范围：D1／D3／D4 的生产壳与前端协议。不含构图工具交互（T08）、曲线与混色面板
（T09／T10）、真 GUI 主路径复跑（T12）。

## 做了什么

**服务侧：一份可消费的构图回执**

- 新增 `crates/lumicraft-service/src/composition.rs`：`CompositionWire` 携带
  `compositionId`、`editGeneration`、`observation`、`source/base/grid/output` 四个尺寸、
  裁框、构图角、源四边形四角与 `cos/sin`。尺寸与映射全部由 core 的 `FrameGeometry` 派生，
  前端不重算旋转。
- `EditorService::composition(observation)`：按观察配方投影文档（`after` 用候选、`before` 保留
  构图去掉颜色与局部、`crop-view` 去掉裁框看完整 G）后返回回执；没有会话报 `no_session`，
  几何非法报文档错误。
- `EditorService::request_preview_composed(...)`：**先核对同代几何再取票**。请求必须带
  `compositionId` 与 `editGeneration`，对不上直接 `service.stale.composition`——旧 G／O 不得
  用来钳新视口，也不得回一帧旧映射。Tauri 的 `prod_preview` 改走这个入口（原地的同名校验删除，
  避免两处规则漂移）。
- `FrameMeta` 增 `composition`，`FRAME_VERSION` 1 → 2：帧因此能自证"属于哪份几何"。
  元数据仍是纯 JSON，像素仍是紧凑 RGBA8，尺寸上限不变。

**生产壳：回执与帧**

- 新命令 `prod_geometry`：一次返回 `after`／`before`／`cropView` 三份回执与共同编辑代次。
- `prod_preview` 用**这次实际渲染的快照**派生帧里的构图（不是再读一次账本），并发给前端；
  请求里的 `compositionId`／`editGeneration` 透传给服务核对。

**前端：先有尺寸，再取片与映射**

- 新增 `apps/desktop/src/geometry.js`（纯函数，node:test 直接跑）：
  `visibleGrid`（工具视图看 G、其余看 O）、`clampOutputRegion`（100% 钳在 **O** 内）、
  `sourceToBase/baseToSource`（整数四分之一转）、`baseToGrid/gridToBase`（绕中心细转）、
  `sourceToVisible/visibleToSource`（按视图扣裁框原点）。
- `frame_gate.js`：帧必须 `version === 2` 且带 `composition`，且 `compositionId` 与本次规划
  一致，否则 `unsupported_version`／`missing_composition`／`stale_composition`。
- `production.js`：
  - 每次预览先取回执，再按回执规划目标（100% 的裁片坐标落在 O 上）；
  - 请求带 `compositionId`／`editGeneration`；帧门禁按同一身份核对；
  - 画完记下"当前画面属于哪份几何"，覆盖层与指针都用它换算（`overlayPoint`、`pointerSource`），
    不再自己"减 crop、反旋转"；
  - 构图工具视图按 G 取片、裁框拖拽按 G 钳制（裁框存 G 不是存 S）；
  - 滚轮平移按 O 尺寸钳制；切图时清空回执、映射与 `lastFrameSeq`，旧帧与旧映射一起作废。

## 证据（判据 → 结果 → 命令）

| 判据 | 结果 | 命令／用例 |
| --- | --- | --- |
| 回执按观察配方给出 G／O：转 90° 后宽高互换、工具视图看整 G、`before` 与 `after` 同几何 | pass | `cargo test -p lumicraft-service composition_reports_rotated_grid_and_the_crop_per_observation` |
| 旧构图／旧代次的预览请求在渲染前被拒（不拿旧尺寸钳新视口） | pass | `cargo test -p lumicraft-service preview_with_a_stale_composition_is_refused_before_it_renders` |
| 切图后旧回执失效（尺寸、身份、代次一起变） | pass | `cargo test -p lumicraft-service switching_source_invalidates_the_previous_geometry` |
| 同一确认快照的预览与 PNG 逐像素一致（旋转路径，帧协议 v2 走通） | pass | `cargo test -p lumicraft-service fine_rotation_export_matches_preview_and_uses_rgba` |
| 四分之一转是整数置换；S↔G 互逆；可见网格选择正确；100% 钳在 O 内 | pass | `node --test apps/desktop/src/geometry.test.js` |
| 帧门禁：版本、缺回执、旧构图、错源、旧视图、旧编辑、旧序号逐项拒绝 | pass | `node --test apps/desktop/src/frame_gate.test.js` |
| 帧编解码在 v2 下往返保留元数据与像素 | pass | `cargo test -p lumicraft-service frame::tests` |
| 门禁 | pass | `./scripts/check.sh`（fmt／clippy -D warnings／全 workspace 测试／Node 41 条／洁净度） |

## 边界与已知缺口（如实）

- **只到协议层**：新会话首帧、视图切换、旧帧拒绝都有自动化证据；真实窗口里的肉眼验收与
  多显示器 DPR 仍归 T12 的 Release 主路径。
- **每次预览都取一次回执**：多一次小 JSON IPC（无像素），换来"尺寸与请求同代"的强约束。
  T08 若发现拖动时延迟明显，可按编辑代次缓存回执；现在先保正确性。
- **构图工具只接了视图**：工具栏按钮、旋转与拉水平、比例锁属于 T08；本任务只保证工具视图
  的尺寸、映射、裁框坐标系与退出清理都正确。
- **前后对比**：`before` 的几何与 `after` 相同（保留构图），所以切「前」不会跳位；真 GUI 的
  逐项核对留给 T12。
- **回执不含颜色**：`compositionId` 只由源尺寸、构图角与裁框决定。曲线／混色变化改的是
  `imaging_id` 与帧的 `editGeneration`，不影响几何身份——这是有意的，避免无谓重建映射。
