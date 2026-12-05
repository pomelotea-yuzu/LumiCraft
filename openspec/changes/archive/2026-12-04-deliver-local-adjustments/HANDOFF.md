# C07 交接（归档，2026-12-05）

`2026-12-04-deliver-local-adjustments` 已归档。后续 C08／C09 与 UI 副线从本页与
`implementation/verification.md` 接手；判据与未测状态不因归档改判。

## 1. 交付了什么

- **多选区局部调整**：画笔、线性渐变、径向渐变三类选区；一张照片最多 8 区、
  共 128 条笔画、每条 512 点、全图 8192 点（擦除同计），超限整次拒绝。
  选区以稳定 ID 定位（创建手势开始时固定，撤销后不复用）；列表选择、停用、删除、
  单区数值复位；局部白名单 `exposure.ev`／`tone.highlights`／`tone.shadows`。
- **文档 schema 3 / engine 0.4.0**：`EditDocument.local_regions` 取代单条 `gradient`。
  v1（C04/C05）与 v2（C06）严格校验后等价迁读：旧渐变→ID 1 的启用线性选区，
  **零 EV 也保留几何**；旧档不得混入 `local_regions`，新档不得混入 `gradient`。
  迁移选区与旧 f32 公式**同二进制逐位等价**（缩小适窗与 1:1 都是）。
- **成像**：`PlanStep::LocalAdjustments` 在曲线/颜色混合之后、构图取样之前；
  文档顺序累加 `w × (EV + C05 高光/阴影响应指数)`，一次 `2^总指数` 乘线性 RGB，
  alpha 不变。禁用区与中性区不进 `imaging_id`，局部不进 `develop_key`。
  画笔按源空间建 64px 网格索引 + 大足迹段兜底，不生成整张蒙版。
- **服务层**：`EditPatch` 增 `LocalRegion`（整区 upsert）/`LocalParam`/`LocalEnabled`/
  `LocalRemove`，按 ID 定位、整批原子。账本新增 `edit_context` 失效：切图、切工具/
  选区、取景或构图变化、Esc、捕获丢失、切「前」→ `invalidate_context()` 取消草稿、
  把意图登记为已结算；迟到 apply 被拒、迟到 commit 得受控回执，新手势可提交。
  命令：`prod_edit_context_bump`。
- **桌面**：右栏「局部」页＝工具子页签（线性/径向/画笔）＋选区列表＋三参数滑杆＋
  停用/删除/复位＋径向羽化＋画笔大小/羽化/擦除；画布三手势（线性两端、径向中心
  与轴把手、画笔加擦）；覆盖层只画当前选中区。前端纯函数在 `local_tools.js`
  （已进 `scripts/check.sh`）。

## 2. 证据状态（如实）

- **pass**：C07-01～05。T01–T11 自动化（含 15 条受影响 ignored 专项实跑，日志
  `artifacts/c07-verification/`）；T12 真 GUI 主路径由交付方实机验收
  （压天空+提主体、构图后选区不动、画笔连续/断笔/擦除、重开续编）。
  逐项见 `implementation/verification.md`。
- **untested / 挂账**：
  - **局部编辑交互卡顿（性能挂账）**：5568×3712 JPEG 上画笔/拖动过程预览明显掉帧。
    初步判断：每个候选补丁触发全帧预览（RAW 重、无增量渲染）。功能正确性已验收，
    优化留后续 change（候选节流与预览合并、局部增量渲染都是候选方向）。
  - 真 RAW 上画笔的专项像素对照未另采（自动化覆盖了合成图与真 RAW 线性）。
  - 把手吸附与羽化观感的像素级验收未做，按 UI 副线迭代。
  - C05 的 B11／B12／L02 与 io 层 21 条 ignored 沿用既有状态，未重跑。

## 3. 接手必读的事实

- 参数 key 发布后不改名；局部白名单是 `LOCAL_ADJUSTMENT_KEYS`（core/local.rs），
  加局部参数要走 `engine_version` 迁移。
- `EditPatch::LocalRegion` 是**整区替换**：画笔候选要带全部既有笔画（前端 `brushPatch`
  从 drag.base 拼合）；服务端按 ID upsert，不按下标。
- 编辑上下文失效是**服务侧权威**：前端 bump 只是触发器；失效后迟到 commit 得
  `Unchanged` 受控回执，**不要**改成报错（前端按回执收敛）。
- 画笔求值按子路径连通、按序合成（加画 max、擦除 ×(1−w)）；改大小/羽化只影响
  后续笔画。稀疏点（低事件密度）按线段连通，是**设计内行为**。
- `tauri build` 不感知 `frontendDist`（`apps/desktop/src`）的 JS 变更：改前端必须
  `touch` 相关文件再 `npm run build:release`，否则二进制里嵌的还是旧资源
  （本轮画笔 bug 二次复现的根因）。
- 真指针自动化：AXPress 可靠；CGEvent 拖动需先 `AXRaise` 抬前台，且事件密度被宿主
  限流（每笔约 4 点）——验收画笔时以"连通、断笔、顺序"为准，不以点数为准。
- 本机 GUI 存档根：`~/Library/Application Support/app.lumicraft.prototype/workspace/`；
  排查"没保存"类反馈先查这里的 `lumicraft.edits.sqlite3`（geometry/params 落没落盘
  一步定位是写侧还是读侧）。

## 4. 版本控制

按授权本地 commit（T01–T05 `1f12e02`、T11 `322cd0e`、修复 `f4535d5`／`e0d0933`、
归档见后续提交）；不 push、不打 tag（双远程同步由用户手动执行）。
