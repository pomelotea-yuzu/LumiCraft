# V3-11 · 实施任务

> 进度说明（2026-12-18）：核心引擎／服务／存档／命令／前端纯函数已完成并通过全量门禁
> （375 node + Rust + clippy + fmt + hygiene）。标记 ✅ 的项有代码与测试支撑；
> 标记 ⬜ 的项尚未落地，集中在前端 GUI 交互接线、固定范围后台生成、冻结队列行恢复与真机走查。
> 本 Change 在这些项完成前**不归档**。

## 1. 蒙版表示与工具

- [x] 1.1 扩展手动蒙版文档、稳定 ID、组件与手势补丁。新增 `manual_mask.rs`（ManualMaskSegment / ManualMask / MaskComponent / ComponentGeometry / EdgeAdjust / 修边 / 反选），schema v17 / engine 0.18.0 全链路接入；`EditPatch::ManualMasks` 整段替换；18 个核心单测 + 旧档逐字节兼容验证。
- [ ] 1.2 接通「局部」入口、作用范围、蒙版与组件列表，完成命名、选中、复制、启停、删除和工具查找定位。前端纯函数（`manual_mask_tools.js`：`createMask`/`duplicateMask`/`removeMask`/`updateMask`）与 `manual_mask_controller.js` 已就绪并有 19 个单测；**主界面 DOM 接线尚未完成**（新建蒙版按钮、组件列表渲染、工具查找定位）。
- [x] 1.3 实现套索与两种渐变的创建和手柄编辑（算法层）。`ComponentGeometry::{Linear,Radial,Lasso}` + 偶奇套索软边求值 + 线性/径向权重复用旧核；套索抽稀纯函数。画布绘制/手柄拖拽的 DOM 接线见 1.2。
- [x] 1.4 实现源坐标画笔、擦除、笔迹采样（算法层）。复用 `BrushStroke`/`BrushIndex` 的源坐标子路径与擦除语义，修边层 `compose_strokes_from`；**可选压感（大小/出力双开关）尚未接线**。
- [ ] 1.5 接通画笔控件、临时平移、大小快捷键及本机预设的保存、使用、重命名和删除。画笔预设纯函数（`DEFAULT_BRUSH`/`upsertPreset`/`removePreset`/localStorage）已完成并测试；**控件与快捷键接线尚未完成**。
- [x] 1.6 接通覆盖组合、反选、边缘调节和独立人工修边。组合求值器 `CompiledMasks`（add=a+(1−a)b / subtract=a(1−b) / intersect=ab，组件反选、整蒙版反选、空蒙版恒空、R5 补集语义、删除/停用首项重算），内缩/外扩/平滑/羽化 8 方向采样，修边层独立于基础重算；单测覆盖。
- [ ] 1.7 接通彩色叠加、黑白、隐藏覆盖和组件单独查看。**覆盖显示的 DOM/画布接线尚未完成**；黑白旁路由 `Composition.monochrome` 在成像层接通（局部颜色项暂停、明暗保留）。

## 2. 范围、光色和 LUT

- [ ] 2.1 从显影工作图实现颜色、亮度取样和固定覆盖对象。`ComponentGeometry::{ColorRange,LuminanceRange}` 数据模型、`RangeBinding` 求值注入、源身份/尺寸/对象版本/内容摘要的绑定契约已就绪；**显影底图取样与分块覆盖对象的后台生成尚未实现**。
- [ ] 2.2 接通范围的后台生成、候选对照、确认和重算。候选/确认语义与过期失效由数据模型预留；**后台生成服务与候选对照 UI 尚未实现**。
- [x] 2.3 接通六项局部光色到共享内核与面板。曝光/高光/阴影沿用旧指数响应，色温/色调/饱和度按 V3-08 同向同单位算子在局部明暗后处理；`CompiledMasks::local_at` 统一求值，exec 四条路径（1:1/邻域/适窗/视口）增量叠加，旧区路径逐位不变；全局黑白旁路局部颜色项。
- [x] 2.4 贯通单 LUT 槽的范围选择、试套、替换、撤销和失联恢复。`LocalLutRef.mask_id` 作用范围（缺省整图兼容旧档），`LocalLutBinding::apply_at` 按蒙版最终权重混合、零覆盖旁路、坏蒙版旁路；成像身份记录范围；2 个核心单测。**范围选择 UI 与删除被绑定蒙版的确认对话框尚未接线**。
- [x] 2.5 更新同步、粘贴和保存个人参数预设的 LUT 适用性。`LutPatch::Skip` 三态：蒙版 LUT 跨照片不适用（跳过并保留目标槽与范围）、显式复位清目标、全图 LUT 强制整图范围；capture_lut/apply/preset 指纹/style_preflight 三处接入；前端 captureLutPatch 范围预告。5 个集成测试验证三态与范围变更是真实变更（`v311_lut_scope_patch.rs`）。

## 3. 保存、出片与交付

- [x] 3.1 接通范围对象与蒙版的事务保存、历史、版本副本和备份。蒙版段随确认文档进快照与存档（schema v17 + archive 读档白名单），等值归一、改名只改内容身份、移除回退；`v311_manual_masks.rs` 集成测试验证提交→快照→存档→重开往返。**固定覆盖对象本体的档库分块存储尚未实现**（当前仅几何/画笔/套索组件走文档内联）。
- [ ] 3.2 贯通适窗、100% 视口、成片预览和单图导出，用像素夹具对照。**现有 LUT 范围/局部求值单测与 br01/c13 冻结对照已覆盖主要路径**；专门的软边/零覆盖/半透明/重叠蒙版像素夹具尚未补齐。
- [ ] 3.3 持久化队列行的冻结文档、资源与输出设置，继续时按原行恢复（审阅 R1）。**部分完成**：`ExportTicket`/`RetiredTicket`/`QueueItem` 已携带并落档冻结确认文档（`frozen_document`），`export_continue` 改用队列行冻结的 variant_id/revision_token 核验；排队后改蒙版保存再续跑会明确受阻（Stale），队列保留待续，不会用新覆盖错片出片（`v311_queue_frozen.rs` 验证）。**未完成**：按冻结文档重建同修订票、以旧覆盖自动出片（当前为 fail-closed 受阻，需恢复对应修订或另开任务）。
- [ ] 3.4 从 macOS 正式入口用真实 JPEG 和已支持 RAW 走通选区、笔画、范围重算、构图、重开和出片。**尚未进行真机走查**；压感无设备时按设备可用性记录。
- [ ] 3.5 统一运行一次全量 `./scripts/check.sh`，合入能力规范、更新索引并归档。全量门禁本轮已绿（375 node + Rust + clippy + fmt + hygiene）；**能力规范合入、索引更新与归档待全部 task 完成后执行**。
