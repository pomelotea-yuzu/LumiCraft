# V3-11 · 实施任务

> 进度说明（2026-12-18）：核心引擎／服务／存档／命令／前端纯函数已完成并通过全量门禁
> （382 node + Rust + clippy + fmt + hygiene）。标记 ✅ 的项有代码与测试支撑；
> 标记 ⬜ 的项尚未落地，集中在画布绘制/手柄拖拽接线、固定范围候选对照 UI、冻结队列行恢复与真机走查。
> 本 Change 在这些项完成前**不归档**。
>
> 本轮追加：固定颜色/亮度范围**后端全链路**（取样纯函数、档库对象表、服务生成/确认/解析、
> 计划/执行注入、Tauri 命令、R2 显影变更重开集成测试）已提交 f66c390；蒙版右栏 DOM 接线
> （蒙版列表/覆盖显示/画笔预设）已提交 60ac789；蒙版像素夹具已提交 8570f93（R6）。

## 1. 蒙版表示与工具

- [x] 1.1 扩展手动蒙版文档、稳定 ID、组件与手势补丁。新增 `manual_mask.rs`（ManualMaskSegment / ManualMask / MaskComponent / ComponentGeometry / EdgeAdjust / 修边 / 反选），schema v17 / engine 0.18.0 全链路接入；`EditPatch::ManualMasks` 整段替换；18 个核心单测 + 旧档逐字节兼容验证。
- [ ] 1.2 接通「局部」入口、作用范围、蒙版与组件列表，完成命名、选中、复制、启停、删除和工具查找定位。前端纯函数（`manual_mask_tools.js`：`createMask`/`duplicateMask`/`removeMask`/`updateMask`）与 `manual_mask_controller.js` 已就绪并有 19 个单测；**部分完成**：`manual_mask_panel.js` 已接通命名蒙版列表、新建/复制/删除/启停/反选、覆盖显示与画笔预设 DOM（60ac789，7 测），`production.html`/`production.js` 已接线；**剩余**：组件列表按选中蒙版展开渲染、画布绘制与手柄拖拽、工具查找定位到蒙版参数。
- [x] 1.3 实现套索与两种渐变的创建和手柄编辑（算法层）。`ComponentGeometry::{Linear,Radial,Lasso}` + 偶奇套索软边求值 + 线性/径向权重复用旧核；套索抽稀纯函数。画布绘制/手柄拖拽的 DOM 接线见 1.2。
- [x] 1.4 实现源坐标画笔、擦除、笔迹采样（算法层）。复用 `BrushStroke`/`BrushIndex` 的源坐标子路径与擦除语义，修边层 `compose_strokes_from`；**可选压感（大小/出力双开关）尚未接线**。
- [ ] 1.5 接通画笔控件、临时平移、大小快捷键及本机预设的保存、使用、重命名和删除。画笔预设纯函数（`DEFAULT_BRUSH`/`upsertPreset`/`removePreset`/localStorage）已完成并测试；**控件与快捷键接线尚未完成**。
- [x] 1.6 接通覆盖组合、反选、边缘调节和独立人工修边。组合求值器 `CompiledMasks`（add=a+(1−a)b / subtract=a(1−b) / intersect=ab，组件反选、整蒙版反选、空蒙版恒空、R5 补集语义、删除/停用首项重算），内缩/外扩/平滑/羽化 8 方向采样，修边层独立于基础重算；单测覆盖。
- [ ] 1.7 接通彩色叠加、黑白、隐藏覆盖和组件单独查看。**覆盖显示的 DOM/画布接线尚未完成**；黑白旁路由 `Composition.monochrome` 在成像层接通（局部颜色项暂停、明暗保留）。

## 2. 范围、光色和 LUT

- [x] 2.1 从显影工作图实现颜色、亮度取样和固定覆盖对象。`manual_mask_range.rs`（core）：ColorRangeRule/LuminanceRangeRule 取样纯函数（环形色相距离+色度闸门+近灰抑制、线性亮度区间+高光保留、排除全透明）+ RangeObjectRef/Binding 契约（R2 不含显影键）；`archive/range_object.rs` 档库对象表（五处 schema 接入）；服务 request/confirm/resolve；计划/执行注入；9 core + 1 档库 + 2 集成测。（f66c390）
- [ ] 2.2 接通范围的后台生成、候选对照、确认和重算。**部分完成**：`prod_request_range_candidate`/`prod_confirm_range_candidate` 命令 + 服务候选生成/确认（f66c390）；右栏加「颜色范围/亮度范围/应用候选/取消」按钮与候选提示，面板控制器 requestRange/confirmRange/cancelRange 接线（颜色/亮度取样、确认后挂范围组件、近灰提示）；10 个面板测试。**剩余**：候选覆盖预览 canvas 与「原覆盖」对照切换、改阈值与主动「重算」的候选失效接线。
- [x] 2.3 接通六项局部光色到共享内核与面板。曝光/高光/阴影沿用旧指数响应，色温/色调/饱和度按 V3-08 同向同单位算子在局部明暗后处理；`CompiledMasks::local_at` 统一求值，exec 四条路径（1:1/邻域/适窗/视口）增量叠加，旧区路径逐位不变；全局黑白旁路局部颜色项。
- [x] 2.4 贯通单 LUT 槽的范围选择、试套、替换、撤销和失联恢复。`LocalLutRef.mask_id` 作用范围（缺省整图兼容旧档），`LocalLutBinding::apply_at` 按蒙版最终权重混合、零覆盖旁路、坏蒙版旁路；成像身份记录范围；2 个核心单测。**范围选择 UI 与删除被绑定蒙版的确认对话框尚未接线**。
- [x] 2.5 更新同步、粘贴和保存个人参数预设的 LUT 适用性。`LutPatch::Skip` 三态：蒙版 LUT 跨照片不适用（跳过并保留目标槽与范围）、显式复位清目标、全图 LUT 强制整图范围；capture_lut/apply/preset 指纹/style_preflight 三处接入；前端 captureLutPatch 范围预告。5 个集成测试验证三态与范围变更是真实变更（`v311_lut_scope_patch.rs`）。

## 3. 保存、出片与交付

- [x] 3.1 接通范围对象与蒙版的事务保存、历史、版本副本和备份。蒙版段随确认文档进快照与存档（schema v17 + archive 读档白名单），等值归一、改名只改内容身份、移除回退；`v311_manual_masks.rs` 集成测试验证提交→快照→存档→重开往返。**固定覆盖对象本体的档库分块存储尚未实现**（当前仅几何/画笔/套索组件走文档内联）。
- [x] 3.2 贯通适窗、100% 视口、成片预览和单图导出，用像素夹具对照。`v311_mask_pixels.rs` 补齐双线性软边、零覆盖、加减相交、反选补集、羽化、重叠、空/坏蒙版旁路、局部明暗/颜色与黑白旁路的像素夹具（6 测，R6）；所有执行路径共用 `CompiledMasks::weight_at` 求值器。（8570f93）
- [ ] 3.3 持久化队列行的冻结文档、资源与输出设置，继续时按原行恢复（审阅 R1）。**部分完成**：`ExportTicket`/`RetiredTicket`/`QueueItem` 已携带并落档冻结确认文档（`frozen_document`），`export_continue` 改用队列行冻结的 variant_id/revision_token 核验；排队后改蒙版保存再续跑会明确受阻（Stale），队列保留待续，不会用新覆盖错片出片（`v311_queue_frozen.rs` 验证）。**未完成**：按冻结文档重建同修订票、以旧覆盖自动出片。经核查 `strict_frozen_rows` 按 `photo_edit` 当前行的 revision_token 命中，改蒙版提交后旧 token 已从当前行消失，队列里的 `frozen_document` JSON 是唯一幸存副本但缺版本/修订元数据与全部附件引用；要做到自动出片须在接纳时把源路径、版本、全部附件引用一并持久化进队列行，并新增一条从冻结文档重建 LUT/人物/皮肤/形变/美妆/自动区/合成/深度/范围附件的出片路径（参照 `retry_retired` 的重建+plan_id 核验），属出片正确性红线路径，需专项设计与测试，不在本轮半成品实现。当前 fail-closed 符合 R1 核心要求（不出错片）与设计 §5「无法复现的行保留说明原因，其他项可继续」。
- [ ] 3.4 从 macOS 正式入口用真实 JPEG 和已支持 RAW 走通选区、笔画、范围重算、构图、重开和出片。**部分完成**：release 二进制（sha256 933abb7a…）正式入口真机走查 8/8（`v3-11-verification/gui/v3_11_acceptance.py`，证据 `c24-verification/gui/v3-11-accept/result.json`）：打开真实 JPEG、局部工具入口、命名蒙版面板与操作按钮、覆盖模式、既有选区工具入口均可见。**受限/未自动化**：画布绘制/手柄拖拽/画笔压感与数值输入 AX 不稳定，按项目长驻规则不死磕，由服务层集成测试与前端确定性单测覆盖；未用 RAW+JPEG 组合逐项走全流程。
- [ ] 3.5 统一运行一次全量 `./scripts/check.sh`，合入能力规范、更新索引并归档。全量门禁本轮已多次绿（385 node + Rust + clippy -D warnings + fmt + hygiene，release 构建成功）；**能力规范合入、索引更新与归档待全部 task 完成后执行**。
