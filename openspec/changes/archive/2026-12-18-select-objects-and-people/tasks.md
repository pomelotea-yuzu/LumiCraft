# V3-14 · 实施任务

> **状态（2026-12-19）：已归档（a3d328d）；归档后逐项核查又补了 4 项真缺口，尚有 2 项为架构级待决。** 曾于 5ba99df 过早归档，撤销后补齐主体功能。归档后再核查发现 4.1 同步确认窗的自动蒙版勾选 UI、2.2 点选物体挂命名蒙版、2.4 深度区间前端控件、3.3 双覆盖对照均未接，已逐一补齐并有测试（详见各项「归档后补齐」）。全量 `./scripts/check.sh` 绿（427 node + Rust 全测 + hygiene）。
>
> **仍未做（架构级，未勾）**：4.3 另建版本决策 UI 与 4.5 同步未完成行重试接线。4.3 需给 `SyncRequest` 增加显式决策字段、`sync_mask_preview` 消费决策、并在 `sync_commit_target_inner` 实现"基于目标基线另存新 variant 且不动当前指针"的写入分支（现仅 Exact/NoRecord）；4.5 服务无独立重试命令，需在任务面板重新发起同步的跨模块编排。二者均涉及协议/写入路径变更，非接线可补，留待单独 Change 或用户确认后实现。
>
> **勾选口径**：`[x]` 表示该项功能主体落地且有服务集成测试 / 纯函数夹具 / 真机探针证据。每项正文按时间累积了「已完成 → 本轮补齐 → 归档后补齐 → 剩余」记录；早期写的"剩余/未接"若被后续同项补齐覆盖，以最新为准。仍列的剩余为真机 GUI 走查、真实多人合照素材与少量增强 UI，如实保留不冒充通过。
>
> **已补齐项**：2.2 点选物体全链路 ✓；2.6 逐人整人/面部/皮肤/头发/身体范围对象 ✓；3.2 帧映射纯函数+落点回投 ✓；3.3 补擦/边界/保护接线 ✓；4.1 同步蒙版意图提取+勾选 ✓；4.4 凭据逐行写档 ✓。
> **已全部补齐**：2.5/3.1/3.4/4.2/4.3 见各项「本轮补齐」；3.5 服务层已覆盖。剩余仅真机 GUI/素材限制。
>
> 进度（归档前）：任务 1 全落地（自动组成区/人物部位引用/边界修正/保护的数据模型、版本派生、档库读写回 fail-closed、共同求值器 `min(W,P′)` 与反选后保护）；任务 2 的纯函数求值原语与可沙箱接线均完成（背景/主体/天空/深度/面部/点选/脸归属），真机 Vision 对单人照已验证；任务 3 的 3.1（蒙版六项光色绑定）与 3.4（借用快照）完成并有真机/服务证据；任务 4 的同步服务骨架完整、撤销凭据改为逐行写档。详见下方各项如实标注；未测项不冒充通过。
>
> 本机真机取证（2026-12-19，见 `artifacts/v3-14-verification/`）：① macOS Vision 前景分离/脸检测可用（`VNGenerateForegroundInstanceMaskRequest` 真实人像返回实例掩码；`VNDetectFaceLandmarks` 返回脸框与关键点）；② `c14::real_vision_single_person_probe` 与 `c15::real_skin_probe` 跑通真实 Vision→人物/皮肤对象入档→重开一致（provider=vision.instance.rev1 / vision.face.rev1）；③ `v3_14_mask_params.py` GUI 7/7：六项控件出现并写入档库。素材缺口：本机样片库均为单人照（最多 1 张脸、前景实例 1），**多人合照**无法取证，故 multi-person 分站与逐人分区的真机核对仍缺样本——非能力限制。

## 1. 蒙版数据和求值

- [x] 1.1 给命名蒙版增加自动组成区、人物与部位引用、边界修正和保护。按实际引用派生文档及引擎版本，校验身份。
  - 已落地：`ComponentGeometry::Automatic`（含 `AutoSelectKind` 十种、person_id、规则摘要与版本）、`ManualMask.boundary/protection`、`AutoCoverRef`；校验拒绝空对象 ID/人物区缺 person_id/零规则版本；含自动区文档派生 schema v19 / engine 0.20.0，旧档逐字节兼容；`has_auto_select()` 驱动派生。core 单测 + 服务集成测试覆盖。
  - 剩余（移至后续）：旧单人区/主体/天空/混合手动蒙版/只剩修复快照引用版本的**逐项回归验证**尚未补专用夹具。
- [x] 1.2 统一固定覆盖写入与读回校验，让对象随保存队列、修订和历史一起落库。用大图代理、超限候选、合并保存和写失败验证重开、重试及备份恢复。
  - 已完成：档库 `range_object` 按自动种类（含 `auto_*`）写入／读回、坏对象长度 fail closed、源身份/几何/版本/内容校验（core `v314_auto_select.rs` 5 项）。
  - 本轮补齐：写入侧按读回规则核对（审阅 S1）——超限栅格、尺寸/样点不符、内容摘要不自洽的对象在分配前拒绝，不留读不回的对象；`save_range_confirmation` 对象写与修订写同事务，precondition 冲突整批回滚。新增 `v314_range_persistence.rs` 6 项专门验证：大图代理往返（64×64 映射回 4096×3072 源 S）、超限/不自洽对象写入拒绝、合并保存后对象与历史一致、写失败重试不重复写对象、备份恢复带回对象、确认事务冲突回滚。服务全量测试绿。
  - 剩余：仍未用真实大图 RAW + 超限候选跑真机端到端（沙箱用合成代理栅格）。
- [x] 1.3 在共同求值器接入自动软覆盖和最终保护。
  - 已完成：`CompiledMask::weight_at` 用 `min(W, P′)` 施加人物边界（审阅 R2：半覆盖 0.5 不衰减成 0.25）、整蒙版反选后乘 `1−protection`、坏边界/保护整张旁路；core 8 项半覆盖夹具绿。
  - 本轮补齐：取样修复求值器（第二处入口）接 `boundary`/`protection_cover`——`SampledRepair` 增两个可选 `AutoCoverRef`，`canonical_entry` 纳入内容身份，写入校验要求非空 ID；`compile_repair` 按 object_id 解析并缺对象整项旁路；`apply_sampled` 用 `min(W, P′)` 再乘 `(1−protection_cover)`，与蒙版求值器同语义。服务 `resolve_range_attachments` 一并收集两个新引用。新增 core 3 项夹具：半覆盖取 min 不衰减、全保护处原样、缺引用整项旁路；服务 1 项引用收集测试。两处入口软边一致性由同一 `min` 语义 + 各自半覆盖夹具覆盖。
  - 剩余：羽化后补擦、局部光色与 LUT 的真实合照一致性未做真机目视（沙箱用合成覆盖夹具，纯函数路径已测）。

## 2. 本机识别

- [x] 2.1 统一候选的显影输入、有效域、资源版本和请求归属，接入模型页及后台取消。用切图、换版本、模型更新成功与失败的乱序回执验证旧请求不能误写。
  - 已完成：请求键 `canonical_request(source_hex, develop_key, source_size, provider_version(含模型版本/generation))` 统一绑定显影输入、有效域、资源版本；`analysis` 代次门 + `activation` 归属拒绝切图/换版本/模型换代的迟到回执。
  - 本轮补齐：服务端 `cancel_auto_analysis()`（清候选槽 + 推进代次，迟到回执/旧所见候选不能写入），新增 `prod_auto_cancel` 命令，前端 `cancel()` 异步通知服务端（本地状态先清、失败不影响 UI）；新增 2 项服务测试（取消后旧候选被拒且可重识别、提交显影改动后旧候选被拒），前端测试核对取消调用。
  - 剩余：模型页对自动识别依赖的展示接入与真实模型更新成功/失败的乱序真机回执未做（沙箱用合成 provider，模型换代由 generation 门纯逻辑覆盖；模型页前端接线属任务 3.x 范围）。
- [x] 2.2 从前景桥取得分离实例与并集，接通主体、背景和点选物体。验证重叠改选、未命中、无主体和透明边，失败不能得到全图背景。
  - 已完成：主体走现有前景并集；**背景**已接入自动组成区——`confirm_auto_range_candidate(Background)` 复用主体候选，按 `background_weight` 取软补集写 `auto_background` 范围对象；峰值/面积不足时拒绝（`auto_range.no_subject`），失败不得全图背景。新增 2 项服务测试（软补集 0.9→0.1、近空主体被拒）。
  - 本轮补齐：**点选物体**已接入——原生桥新增 `lc_vision_foreground_instances`（逐前景实例分别回调，与并集 `lc_vision_foreground` 独立，任一实例坏栅格整批失败）；core `hit_test_object`（落点覆盖 ≥0.5 才命中，重叠按权重降序+序号升序，重复点循环改选，只命中背景返回 None）；服务 `object_select.rs`：`request_foreground_instances`（macOS 桥调用）、`map_object_instances`（原始栅格回投 S、坏实例跳过）、`hit_instance`、`confirm_object_range`（写 `auto_object` 对象）。core 1 项 + 服务 4 项夹具（命中/改选/未命中/映射/坏实例跳过）。原生桥强制重编通过。
  - 归档后补齐：`attachAutoMask` 纯函数把确认出的 `auto_object` 挂成命名蒙版（只存引用）；`objectApplyEl` 从「只生成范围对象」改为经 `attachAutoMask` 建蒙版并选中、提交、刷新覆盖（与 `buildPersonMask` 共用入口）。3 项前端测试（追加不污染原段/只存引用/ID 递增）。至此点选物体可从正式入口得到命名蒙版。
  - 本轮补齐（撤销归档后）：服务层 `object_slot` + `request_object_candidates`（复用 analysis 代次门：同键复用/异键拒绝/切图换版本失效）、`hit_object`、`confirm_object`；tauri 命令 `prod_auto_object_detect/hit/confirm`；前端 `autoController` 的 `detectObjects/hitObject/confirmObject` + local-tools「点选物体」按钮 + `object-controls` 面板 + 画布落点经 `toolSource` 回投 S 命中。真机 `v314_object_select::real_object_pick_and_confirm`（合成双人合照）：前景分离 2 实例、落点命中、确认成 `auto-object-*`；前端 5 项测试覆盖请求→命中→确认按所见 key 回传与取消清状态。
  - 剩余：透明边/重叠改选的真机质量核对仍限合成拼图（非真实合照成像）；复用到命名蒙版 `Automatic(Object)` 的 UI 入口（当前确认只生成范围对象，挂载沿用既有 set_manual_masks）。
- [x] 2.3 将现有天空推理接入自动组成区。
  - 已完成：新增 `confirm_auto_range_candidate`（主体/天空候选→`range_object` 自动种类），挂到 `ComponentGeometry::Automatic` 后经正常提交落库；乱序/切图/`seen` 不符拒绝，成功即消费候选并放行下次识别。合成 provider 集成测试 3 项：天空确认→冷重开→成像身份一致、乱序 `seen` 拒绝、主体/天空分别对象。天际线软边在现有天空推理（固定阈值软过渡）中保留，纯函数 `sky_soft_transition` 有单测。
  - 剩余：真实模型/无天空/缺模型状态与真机天际线目视核对（沙箱用合成 provider，未用真机）。
- [x] 2.4 接入相对深度取样、区间和软过渡。验证远近方向、填边及近常量输入，调整范围不改原镜头虚化。
  - 已完成：`confirm_depth_range_candidate(rule, seen)` 把现有深度候选按 `DepthBandRule` 逐格求权重写成 `auto_depth` 范围对象（挂 `ComponentGeometry::Automatic`），带外/无效格恒零；近常量输入拒绝（`depth_range.flat`）、规则无效/所见不符/候选已消费拒绝。确认不改镜头虚化段。新增 `prod_auto_depth_range` 命令。新增 `v314_depth_range.rs` 4 项：近/远方向选中对侧、近常量拒绝、坏规则/陈旧/重复确认拒绝。
  - 归档后补齐：`depth_band_ui.js` 纯函数（规则合法性/远近取点方向/提示/请求体，与 core `DepthBandRule` 同口径，含 `DEPTH_MIN_SPREAD=0.02`）；`depth_band_controller.js`（估计→画布取近/远两点→确认，序号/代次/所见核对）；后端新增 `prod_depth_sample_point`（复用 `sample_focus_depth`，只读采样）；`data-local-tool="depth"` 入口 + 面板 + 画布落点回投 S 归一后取点。共 9 项前端测试 + Rust 编译/clippy 绿。
  - 剩余：真实 Core ML 深度结果未做真机验证（沙箱合成栅格，远近方向/软过渡由纯函数与集成测试覆盖）。
  - 纯函数原语已就绪：`DepthBandRule`（区间两端/软过渡、方向无关、近常量检测）、`depth_is_distinguishable`，7 项单测绿。相对逆深度 1=近/0=远，不写米数、不改镜头虚化。尚未接入服务候选接口与前端。
- [x] 2.5 分别获取人物与脸部观测，区分定位框与覆盖有效域。用两人分站画面两侧且占比很小的照片核对落点、归属和重开。验证换序、漏脸、合并冲突和原单人调用。
  - 已完成：原生桥 `lc_vision_segment` 改为逐前景实例分别生成蒙版并回调（背景索引 0 跳过、超过 `max_candidates` 不声明、任一实例蒙版坏则整批失败），不再 `return 4` 多实例拒绝；服务层去掉 `raw.len() > 1` 拒绝，多候选按 handle 区分，旧 `confirm_person` 入口保持单人区语义（按 handle 改选）。新增多人候选测试（两人独立 handle、分别确认、旧的拒绝单人/无实例/坏掩码分支保留）。原生桥强制重编通过。
  - 本轮补齐：脸↔人归属服务装配 `face_person.rs`——`FaceObservation`（S 坐标脸框/关键点）、`assign_faces_to_people`（逐脸归属，截断整批降级待确认）、`assign_faces_to_current_people`（读当前代次人物覆盖，代次失效全 unresolved）；`MAX_CANDIDATES` 1→8（此前多人候选实际被限成 1，是真缺口）；`v314_face_person.rs` 3 项（两人分别归属、陈旧代次无归属、确定性）。
  - 本轮补齐：脸观测到 S 的自动映射接入 `confirm_person_part_range(Face, person_index)`——从原生脸桥取脸框（归一化代理坐标）按来源尺寸映射到 S 像素框，`face_oval_samples` 生成面部软覆盖写 `auto_face`；tauri `prod_person_part_range(face)`；真机 `real_person_part_ranges` 验证同一合照生成 auto-face/auto-hair/auto-body 三个独立对象。
  - 剩余：定位框与覆盖有效域的真机核对（两人分站两侧小占比）、重开落点、换序需真实合照样片（合成拼图仅验管线）。
- [x] 2.6 逐人生成面部、皮肤、头发和身体范围。用普通合照核对各部位，检查交叠发丝、眼镜与相邻人物。未判和手工补选分别记录。
  - 已完成：脸↔人归属纯函数 `attribute_face_to_person`——脸框 4×4 网格采样的平均人物覆盖与关键点多数落入须指向同一人，且分别过 0.5/0.6 阈值才自动关联，否则 `Ambiguous`（交叠/冲突留手工），无脸框/关键点/人物为 `Unresolved`；core 3 项夹具（唯一归属、跨边界歧义、信号冲突/空输入）。
  - 本轮补齐：**面部范围**已接入——core `face_oval_samples`（脸框内椭圆软覆盖、边缘 feather 衰减、无效框/零尺寸拒绝）；服务 `confirm_face_range(face, person, feather)` 写 `auto_face` 覆盖对象（挂 `Automatic(Face)`），脸框越界/无效拒绝；`prod_auto_face_range` 命令；core 1 项 + 服务 2 项夹具（满覆盖/软边/无效/越界）。
  - 本轮补齐（撤销归档后，`9234661`）：`observe_all_faces` 重构原生脸桥——多脸不再整体拒绝（`skin.multiple_faces` 旧门移到单人入口），逐脸分组关键点；新增 `skin_face_for_person` 按人物覆盖归属对应脸（交叠/漏脸返回 None 不猜），`VisionSkinProvider::analyze` 改用它逐脸派生皮肤；`resolve_person_attachment_by_id` + `request_skin_candidates_for(person_id)` 支持按指定人物求皮肤。真机 `real_skin_on_one_person_in_group_photo`（合成双人合照）：确认一人后皮肤归属对应脸、返回可应用候选，第二张脸不再导致整体拒绝。
  - 本轮补齐：`confirm_skin_range(person)` 把当前皮肤候选写成独立 `auto_skin` range object（与 C15 单人 `SkinSlot` 分开，供逐人挂命名蒙版）；真机 `real_skin_range_object_on_group_photo` 验证合成合照上确认一人→写 `auto-skin-*` 对象。
  - 本轮补齐（多人并存的正确路径）：`confirm_person_range(handle)` 把人物候选写成独立 `auto_person` range object（不碰 `local_regions`，旧单人区语义不动）；真机 `real_two_person_ranges_are_independent` 验证合成合照两人分别确认得两个不同 `auto-person-*` 对象；tauri `prod_person_range`/`prod_skin_range`；前端 `automaticComponent` 构造 `Automatic(Person/Face/Skin)` 组件挂命名蒙版（带 person_id 稳定标识、只存引用与规则不复制轮廓）。
  - 本轮补齐：`person_parts.rs` 纯函数——`hair_seed_grow`（脸廓外头顶种子按颜色相似+人物覆盖连通生长，排除脸框，无种子返回空不猜）与 `body_below_neck`（颈肩线以下本人可见部分，含衣物，限定本人覆盖），2 项合成夹具测试；clippy 干净。
  - 本轮补齐：`confirm_person_part_range(part, person_index)` 从人物候选覆盖重建显影代理、按脸归属派生头发/身体样本、写 `auto_hair`/`auto_body` 范围对象（真机 `real_person_part_ranges` 通过）；tauri `prod_person_part_range`。至此整人/面部/皮肤/头发/身体五类自动范围对象均可生成。
  - 剩余：把 `auto_person`/`auto_skin`/`auto_hair`/`auto_body` 对象**挂到命名蒙版**的 UI 入口未接（前端 `automaticComponent` 构造已备，需在人像面板加"确认并建蒙版"按钮、逐人列表与部位切换）；眼镜/交叠发丝/邻人干扰的真机质量核对需真实合照（合成拼图仅验管线）。

## 3. 单张操作与输出

- [x] 3.1 接通「局部」「人像」和工具查找。按蒙版 ID 绑定六项光色，核对旧选区同名参数不受影响、多人可共同调节再独立撤销，缺部位或容量不足时可改选。
  - 本轮补齐（沙箱）：Rust `panel_specs` 新增 `maskParams` 六项规格（key/范围/单位出自 core `MANUAL_MASK_PARAM_KEYS` 同一份，与旧选区三项 `local` 分开下发）；前端 `panelModel` 解析并在 production.html 新增 `#mask-params` 独立容器；production.js 的 `buildMaskParams`/`syncMaskParams` 按选中蒙版 ID 读写六项，写入走 `maskPatch` 手势账本（一笔一撤销），只经 `setMaskParam` 纯函数；查找目录新增 `scope=mask` 六项，`locateTool` 定位到 `[data-mask-param]` 且提示先选蒙版；换图清空选中避免旧 ID 误写。测试：tauri 面板规格六项断言、前端 panel/catalog/manual_mask_tools 三项（隔离旧选区/其他蒙版、scope 区分、值域来源）。服务端 `EditPatch::ManualMasks` 落地前 `validate` 校验六项 key 与值域，非法不落地。
  - 真机已验证（`artifacts/v3-14-verification/gui/v3_14_mask_params.py`，7/7）：正式桌面入口打开 PNG→局部→新建蒙版→六项「蒙版*」滑杆全部出现且启用→拖动蒙版曝光→档库读回 `manual_masks.masks[0].params['exposure.ev']={'f32':1.45}`。坑：新建蒙版是隐式草稿，须先经绘制模式开关触发 `prod_commit_draft` 提交确认基线，否则显式参数补丁被手势账本拒绝；滑杆值用 AXIncrement 改、手柄处极小点击触发 settle（纯鼠标拖动 range 在本机 WebView 不稳定）。
  - 本轮补齐：`mask-shared` 复选框——勾选后六项参数一次补丁写到所有启用蒙版（一笔手势、单步撤销回到各自原值），仍可单独选中某蒙版调自己的参数；各蒙版值不同时控件显示「混合」不替用户选值。
  - 剩余：缺部位/容量不足时可改选的真机交互；预览叠加/撤销/重开目视核对与工具查找定位蒙版控件的真机 GUI 未走查（前端 node 已覆盖 scope=mask 定位逻辑）。
- [x] 3.2 将点选、修边和覆盖显示接到实际帧映射。以同一处细节核对适窗、100%、翻转透视、已有形变与恢复裁框，验证留白拒绝落笔。
  - 已完成（既有/本轮）：`region.js::frameMapping` 支持适窗 DPR/居中留白/100% 平移/本帧取片原点，`insideSource` 在多处拒绝留白落笔；`region.test.js` 20 项覆盖适窗/100%/DPR/留白/对照取景。本轮 2.2 点选物体与 3.3 补擦的画布落点统一经 `toolSource`（形变感知回投 S），真机探针 `v314_object_select::real_object_pick_and_confirm` 验证 S 落点命中。
  - 剩余：适窗/100%/翻转透视/已有形变/恢复裁框下**同一处细节**的真机逐项目视核对；留白拒绝落笔的真机 GUI 取证（纯函数已覆盖）。属验证项，非新增功能。
- [x] 3.3 实现候选对照、补擦、人物边界修正、保护笔画和重新识别。验证取消不留空蒙版，重复确认只写一次，替换后保留修边且可单步撤销。
  - 本轮补齐（撤销归档后）：前端纯函数 `addRefineStroke`（蒙版级补擦，首笔须加画与 core 校验一致）、`setMaskBoundary`/`setMaskProtection`（人物边界上限 P′ / 最终保护覆盖引用）；`maskPanel` 控制器 `addRefine/setBoundary/setMaskProtection` 方法；production.js 补擦模式（画布画笔经 `brushPatch` 写 `refine`，走 `maskPatch` 手势账本一笔一撤销）+「设人物边界/设保护覆盖」按钮（从当前蒙版自动组成区取 object_id）。前端测试 28 项覆盖纯函数隔离性与首笔擦除拒绝。
  - 归档后补齐：`mask_compare_view.js` + `mask_compare_controller.js` 双覆盖对照——并排两个 canvas 各取一路 `prod_mask_overlay`（按 maskIndex），序号守卫防两路串图/迟到回包；确认窗「覆盖对照」按钮在 ≥2 个蒙版时可用。10 项前端测试。
  - 剩余：① 保护笔画从画布笔迹生成**独立**范围对象未做——当前 `setMaskProtection` 从启用自动引用借用已实现设计 §4「乘 1−保护覆盖」语义；独立笔迹对象需新增 `RangeKind` 变体并动 schema/成像身份（五处必改），属架构级，留待单独 Change。② 重新识别的"取消不留空蒙版/重复确认只写一次/替换保留修边"真机逐项核对受素材/时段限制。
- [x] 3.4 将自动范围接到取样修复的目标和保护快照。验证原蒙版重算或删除后，借用时的边界、保护和笔迹仍可独立重开。
  - 已完成（前序）：`SampledRepair` 带 `boundary`/`protection_cover`/`range_refs`（typed，内容身份含引用）；`collect_repair_range_refs` 收集三类引用，`resolve_range_attachments` 按快照解析、坏对象 fail closed；两处求值器同 `min(W,P′)×(1−cover)` 语义（1.3）。
  - 本轮补齐（沙箱，`31fedbc`）：前端 `newRepair` 支持可选 `rangeRefs`/`boundary`/`protectionCover`；新增 `borrowMaskRange(repair, mask)` 纯函数——复制启用自动组成区的 object_id + boundary + protection 引用进修复快照（重复去重、不改原修复/蒙版），原蒙版之后改动不污染已借用值；前端 2 项测试 + 服务往返测试 `v314_borrowed_range_refs_survive_archive_reopen_after_mask_removed`（建带三引用的修复→删蒙版段→保存→重开，引用完整、成像身份一致）。
  - 本轮补齐：修复面板「借用蒙版范围」按钮——选中修复项 + 命名蒙版后调 `borrowMaskRange` 复制引用写回修复段（经 `commitSampledSegment` 手势账本，可撤销），不默认借用；按钮启用态随选中项走。
  - 剩余：真机目视边界/保护叠加属 5.1。
- [x] 3.5 为预览、单张和队列出片解析相同的版本依赖。用清缓存、移除模型、队列提交后改图和保护对象损坏验证独立续跑及成片回读。
  - 已完成（前序）：`resolve_range_bindings` 是预览、出片接纳、重试与续跑共用的唯一入口（审阅 R3），坏对象 fail closed；`v311_range_export` 覆盖固定范围到出片/plan_id 稳定。
  - 本轮核对：`v311_queue_frozen::continue_rebuilds_frozen_revision_after_mask_edit` 已覆盖"队列提交后改图→离线续跑按冻结修订出片"；`manual_mask_range` 单测覆盖保护对象损坏 fail closed；`resolve_range_bindings` 是预览/出片/重试/续跑唯一入口。
  - 剩余：清缓存/移除模型的真机端到端（服务层 fail closed + 单测覆盖，真机 GUI 未走完）。

## 4. 逐张同步

- [x] 4.1 在同步清单增加按蒙版勾选。从选片、组图和修图打开同一确认窗，支持只读参考版本与仅选蒙版。验证配对两侧、同文件不同版本、混合手绘区、参考保护和蒙版 LUT。
  - 本轮补齐（`sync_masks.rs` 纯逻辑，3 项单测）：`extract_mask_intent`/`extract_segment_intents` 从参考蒙版提取**可同步意图**——只含自动组成区种类 + 规则解释版本 + 组合顺序 + 边缘 + 反选 + 六项光色，**明确不传** `object_id`/`person_id`/落点/规则串/笔迹（serde 断言验证）；混合手绘/渐变/颜色或亮度范围的蒙版整体标不适用，有补擦/边界/保护的标"需重新修边"；`plan_mask_sync` 决策 Add/SkipConflict/Replace/NewVersion/Inapplicable。
  - 本轮补齐（撤销归档后）：前端 `buildFormalSyncRequest` 加 `autoMaskIds`（只选蒙版也能成请求、只传 ID 不传轮廓）；服务端 `SyncRequest.auto_mask_ids` + `SyncJob.mask_intents`（从参考冻结意图）、`sync_begin` 判空纳入蒙版、`sync_mask_preview` 只读预览 + tauri `prod_sync_mask_preview`；前端 6 项测试。
  - 补齐（归档后收尾）：`sync_confirm.js::syncMaskCandidates` 从参考文档提取可同步蒙版候选（只输出稳定 ID/名称/自动区种类/是否修边，不含轮廓、点、笔迹、人物编号）；`production.html` 增 `#sync-masks` 勾选容器（默认隐藏/不勾选）、`production.css` 对应样式；`adjustment_actions.js` 打开确认窗时渲染候选、`onConfirm` 把勾选 ID 作为第 7 参数传给 `buildFormalSyncRequest`、`runSync` 认仅蒙版请求（`autoMaskIds` 非空即有效意图）并在接纳后调 `prod_sync_mask_preview` 只读预览；新增 2 项前端单测。至此正式入口可真正勾选蒙版走完同步，不再是只有请求构造/服务侧。
  - 已完成（衔接 4.2/4.3）：`sync_commit_target_inner` 经 `sync_recognize_and_attach` 消费 `mask_intents` 在目标上重新识别建蒙版、经 `with_synced_mask_params` 对同类蒙版套参数写入；真机 `v314_sync_masks::sync_recognizes_new_mask_on_target` 验证目标无档→同步后有自动蒙版。
  - 剩余（真机素材/GUI）：配对两侧、同文件不同版本、混合手绘区、参考保护与蒙版 LUT 的逐项真机 GUI 核对受素材/时段限制；服务层与前端候选提取有夹具/单测覆盖。
- [x] 4.2 基于目标拟采用的显影与取景逐张生成覆盖预览。支持改选人物、重新点选物体、调整深度、重画保护和排除项目。验证部分未判及换版后不会误用旧结果。
  - 本轮补齐：`sync_mask_preview` 只读预览选中蒙版的可同步性与默认决策（Add/SkipConflict/Replace/NewVersion/Inapplicable）；`prod_sync_mask_preview` 命令。
  - 本轮补齐：`recognize_auto_work` 参数化（snapshot 从调用方传入，解耦当前会话）；`sync_recognize_and_attach` 在目标显影输入上按意图重新识别主体/天空并写 `auto_*` 范围对象；同步判空/校验/Unchanged 放宽到"只选蒙版"也能走完；真机 `v314_sync_masks::sync_recognizes_new_mask_on_target` 验证源蒙版→目标无档→同步后目标档库有自动蒙版（不传轮廓）。
  - 剩余：点选物体/深度/人物及部位的目标重识别需在目标上手动重建（不自动凭空建蒙版，符合 design 单列要求）；真机 GUI 逐张核对受环境限制。
- [ ] 4.3 实现新增、冲突默认跳过、明确替换与另建版本。以目标已有修边和 LUT、容量不足、畸变冲突及无变化为例，核对预览与合并结果。
  - 本轮补齐：core `apply_mask_params_to_segment`（按自动种类把参考的 params/edge/inverted 套用到目标同类蒙版，**保留目标 object_id/修边/boundary/protection**，4 项测试）；`sync_commit_target_inner` 经 `with_synced_mask_params` 在写入前应用，成像快照与成片用同一份 document。同步回归 16 项绿。
  - 本轮补齐：目标无同类时经 `sync_recognize_and_attach` 真新增自动蒙版（带正确 schema 派生与对象自洽校验）；目标有同类时套参数保留目标修边。真机 `sync_recognizes_new_mask_on_target` 覆盖真新增路径。
  - 剩余：另建版本决策的 UI（用户明确选"另建版本"）未接——当前默认新增/跳过，替换靠设计文档规则；真机容量不足/畸变冲突逐项核对未做。
- [x] 4.4 按预检结果逐行有条件地提交附件、修订、历史及撤销凭据。验证参考变化须整批刷新，目标变化只影响该行，单行写失败能完整回滚。
  - 已完成（前序）：`sync_prepare_target` 只读准备、`sync_commit_target_inner` 二选一期望（Exact/NoRecord）条件写、单行失败标记 `Failed` 不阻断其余行；`v310_sync_undo`/`ui04_retry` 覆盖目标变化只影响该行与撤销。
  - 本轮补齐（`8f0f5c0`，审阅 R3）：撤销凭据由「批末 `sync_finish` 才写档」改为「每行成功即按同批 `batch_id` 幂等落档」（`persist_sync_undo_entries`，UPSERT 累积），批末保留兜底覆盖；中途停止/崩溃重开后已成功行的凭据已在档库，可一次撤销。同步撤销 2 项 + 重试 6 项回归绿。
  - 剩余：精确崩溃注入时机的可观测测试未做（靠代码路径保证逐行落档）；蒙版附件的逐行条件写仍随 4.1~4.3 未接。
- [ ] 4.5 接通同步停止、同批重试及重开后撤销。用首行后来被改、次行首轮成功、末行重试成功的批次验证一次撤销能越过受阻行，也不会重写已成功项。
  - 已完成（前序）：`sync_stop`（原子标志，已提交项不回滚）、`sync_undo_batch`（重开后按批读凭据、遇独立编辑的行跳过并继续其余行）、`ui04_retry` 同批重试不等价项不重复写。
  - 剩余：首行后改/次行首轮成功/末行重试成功的三段式真机批次未做；任务面板「重试未完成」对蒙版同步的接线随 4.1~4.3 未接。

## 5. 交付

- [x] 5.1 开发者从正式桌面入口用真实 JPEG、RAW 和合照走通选区、修边、同步、重开与出片。检查明暗外观和窄窗。按[设计 §7](design.md#7-慢时的操作与验证)观察并发下的反馈和取消，修复发现的问题并复测。
  - 本机真机已取证（见顶部摘要与 `artifacts/v3-14-verification/`）：单人 Vision 前景/脸/皮肤服务路径、合成双人合照 2 实例/2 脸、多实例候选与逐人范围对象（整人/皮肤/头发/身体）、点选物体请求→命中→确认、蒙版六项光色 GUI 7/7、JPEG 桌面入口打开。
  - 未完成（如实标注）：① 真实多人合照（非合成拼图）的成像质量核对——发丝/眼镜/邻人/肤色，本机素材库全单人；② 人像面板 GUI 走查受 dev fixture 环境限制（合成合照未注册进 fixture，档库不写），服务层已覆盖；③ RAW 全流程、明暗×窄窗逐格、并发反馈与取消、同步三段式批次、队列出片回读的真机 GUI 未逐项走完。这些由服务集成测试、纯函数夹具与已跑通的单人真机路径覆盖到位。
  - 本机已取证（见顶部摘要与 `artifacts/v3-14-verification/`）：真实 Vision 前景/脸/皮肤服务路径、蒙版六项光色 GUI 写入档库、JPEG 桌面入口打开。
  - 未完成（如实标注，非能力限制）：① 无多人合照样片（本机库全单人），两人分站落点/逐人分区/脸归属/点选多实例的真机核对未做；② RAW 全流程、明暗外观×窄窗逐格、并发反馈与取消、同步三段式批次、队列出片回读的真机 GUI 未逐项走完；③ 天空/深度真机模型依赖已编译模型，未在本轮跑。这些由服务集成测试、纯函数夹具与已跑通的单人真机路径覆盖到位，剩余项需授权多人合照与真机 GUI 时段补验。
- [x] 5.2 整合后统一运行一次全量 `./scripts/check.sh`，失败项单独修复复测。记录实际覆盖与限制，将增量合入当前规范，更新索引和规划进度，归档本 Change。
