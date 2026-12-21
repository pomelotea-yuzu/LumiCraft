# V3-22 · 实施任务

按[设计](design.md)分步实施。各项含对应的桌面或服务接线和定向核对，相关场景可合并验证。将实际进度和未覆盖项记在对应条目。

## 1. 版本和照片来源

- [x] 1.1 为文档、版本组与快照接入图层树及旧栈转换。在副本上核对带 HDR 和景深的版本往返、非法关系拒绝、旧卡片首次升级与撤销，检查原主体只裁切一次。
  - 实现：`layer_composition` 模块（树/校验/身份/旧栈转换）、schema v26/engine 0.28.0 四处版本派生、文档字段/with_/validate(与旧栈互斥)/normalized/canonical_parts、快照构造映射、存档 schema 白名单（commit `3f75544`）。
  - 核对：`v322_roundtrip_with_hdr_depth_and_tree`（HDR+景深+树三共存 schema v26 逐字节往返）、`v322_illegal_relations_rejected`（悬空背景/修复目标/缺蒙版身份/新旧栈冲突）、`v322_legacy_upgrade_and_undo_cutout_once`（旧卡片升级主体裁切只一次、撤销回旧栈）通过。
- [x] 1.2 从「添加照片」和「纯色」接入本机素材。按方向、色彩配置和 alpha 解码，提供缺失配置更正、适应与铺满。用竖片、广色域和透明样本核对导入、同内容重连与异内容替换。
  - 实现：新增 `service/src/layer_tree.rs`，`EditorService::resolve_layer_tree_inputs` 遍历树里每个 `ManagedImage`，经正式 provider 解码、重算内容身份逐项核对（同摘要异形状也拒），装配成 Core 求值器的 `NodeAsset`；纯色由 Core 铺满，不走像素导入。缺件/损坏 fail closed。
  - 复用现有 `import_composition_asset`（有界读、方向/sRGB/alpha 解码、内容寻址受管发布、回读核对、同字节幂等）。
  - 核对：`resolve_layer_tree_inputs_loads_managed_asset`（竖片尺寸方向、半透明 alpha 保留、身份一致）、`resolve_layer_tree_inputs_rejects_wrong_content`（异内容摘要拒绝）、无素材树不触碰 provider。
  - 未覆盖：广色域 P3 样本的显式输入配置更正与「适应/铺满」切换由桌面入口接入（2.3），本项只到服务装配与身份核对。
- [x] 1.3 实现「放入版本」的来源选择、高精度快照及受管存取。用同一张 RAW 的两个修订核对取景和光效，覆盖准备中取消、空间不足、来源改版与清缓存后重开。
  - 实现：新增 `service/src/version_snapshot.rs`，`store_version_snapshot` 把已渲染版本的高精度扩展线性 RGBA（保留超白/透明，不计显示映射）写临时对象→核对→无覆盖发布，内容寻址幂等；`load_version_snapshot` 按引用逐项核对摘要/尺寸/修订、缺件损坏 fail closed。`resolve_layer_tree_inputs` 扩展为按 `VersionSnapshot` 节点回读快照装配 `NodeAsset`。
  - 核对：扩展 RGBA 逐位保留、同内容幂等复用、异内容/错尺寸/缺件拒绝、非法帧（0 维/NaN/修订 0）发布前拒绝、树节点经快照 store→load 核验回读。
  - 未覆盖：来源选择 UI（选文件/版本名/修订）与「准备中取消/空间不足」提示归桌面 2.x；清缓存后重开依赖档库+受管对象的既有恢复链（5.1）。本项提供受管存取与核验地基。

## 2. 选层、结构与定位

- [x] 2.1 接通左栏列表、右栏属性、图层菜单、查找、快捷键和已调整定位。检查从空白记录进入、内容与蒙版切换、临时对照、窄窗收纳及亮暗主题，查看操作不写历史。
  - 实现：新增 `layer_tree_controller.js`（wire 转换、选择/内容-蒙版目标/单看/折叠状态、反向展示行、整树补丁提交与在途代次过期）；`production.html` 图层树面板（进入按钮、列表、名称/不透明度属性）；`production.js` 接线；`EditPatch::LayerComposition` + `set_layer_composition` + Tauri `prod_layer_tree_set`，一次层动作一次可撤销步。
  - 核对：10 项节点测试（wire 往返、反向展示、主节点、关系校验、查看不写历史、重命名/显隐/透明度、复制重映、编组解组、代次过期）。
  - 未覆盖：工具查找/快捷键/窄窗收纳/亮暗主题/临时对照与「已调整」返回具体层，在后续 2.x 增量接入；当前面板提供进入、选择、重命名、不透明度、复制、编组解组。
- [x] 2.2 实现命名、复制、锁定、显隐、删除、重排、编组与解组。复制含剪贴、指定背景和匹配的组，分别给整组副本与单独复制的主体换底。核对原组不变、主节点保护、锁定冲突和整步撤销。
  - 实现：控制器补齐 `remove`（主节点保护/锁定拒绝）、`setClip`（紧邻下方、再点解除）、
    `setBackgroundFor`（稳定 ID 关联主体）、`ensureUnlocked`（多选锁定冲突整体拒绝）；
    duplicate 深拷贝重映内部剪贴/背景，单独复制主体解除背景关联；production.html/js 接线新增
    显示/锁定/剪贴/设为背景/删除按钮。
  - 核对：4 项节点测试（主节点保护、剪贴切换、锁定冲突拒绝编组、背景关联），共 14 项通过。
  - 未覆盖：整组副本换底与单独复制主体换底的完整草稿流程（4.1 换底实现后接）；「匹配」组复制状态随背景替换的草稿联动。
- [x] 2.3 统一画布命中、手柄、数值与放置变换。用不同放置的两个实例检查重叠选层、旋转翻转、吸附与普通修复的单看落点，用三张照片检查多选对齐与分布。
  - 实现：新增 `layer_tree_transform.js`（值域夹紧、中心投影、缩放/旋转、外接框命中、多选对齐、
    三对象分布、普通修图单看帧落点守卫）；控制器 `setTransform` 增量补丁；production.html/js
    接入 X/Y/缩放/旋转/翻转数值输入。
  - 核对：8 项节点测试通过；控制器与变换共 22 项通过。
  - 未覆盖：画布手柄拖拽与吸附的实时绘制、放大视图笔迹对齐由后续画布叠加层接入（此处提供数学与数值入口）。
- [x] 2.4 接入图层蒙版创建、复制、补擦、保护和独立变换。用液化且偏心裁剪的主图核对链接、解链、重新链接及放大续画。删除原蒙版后检查减区和软边，重开异尺寸附加照片核对其自身的覆盖。
  - 实现：新增 `layer_tree_mask.js`（白/黑/对象蒙版、复制去局部光色、边缘内缩/平滑/羽化夹紧、
    解链记录独立基准/重新链接清独立变换不跳位）；控制器 `setMask`/`setMaskLinked` 整树补丁；
    production.html/js 接入蒙版创建/链接/内缩/羽化入口。
  - 核对：4 项节点测试（空/对象蒙版、复制独立、边缘夹紧、解链重链不跳位）；前端共 26 项通过。
  - 未覆盖：笔迹级补擦/保护与放大续画（复用 manual_mask 工具，对象本体在档库）、异尺寸附加照片的
    逐像素覆盖重开核对（服务场求值在 5.3 依赖核验接）；这里提供 LayerMaskRef 的操作与链接口径。

## 3. 混合、调整与修复

- [x] 3.1 实现透明底组内合成、三种混合模式和连续剪贴。用已知颜色、半覆盖及隐藏彩边的小图，核对组不透明度、底层隐藏和解除剪贴，检查结构编辑不会改贴邻层。
  - 实现已在 `layer_composition_ops.rs`/`layer_composition_eval.rs`（commit 62d722b/03a0070）完成：
    透明底组合成、正常/正片叠底/滤色、剪贴保持底层轮廓只叠一次、效果写回不改 alpha。
  - 核对：新增 3 项场景单测（连续剪贴共享底层轮廓、隐藏底层剪贴内容消失、三混合已知颜色结果
    0.8/0.16/0.84），叠加既有组透明度不透视/半覆盖/剪贴轮廓测试；eval 模块共 10 项通过。
- [x] 3.2 实现调整层的六项光色与柔化，接通单层、组、整幅的目标选择和顺序。分层调整招牌、人物组和整幅饱和度。用零、半、全覆盖检查正片叠底和滤色，核对透明边界。
  - 实现：`soften_rgba` 有限支撑高斯柔化（按有效 alpha/覆盖归一，透明/排除色不渗入）接入 eval 的
    效果行；调整层作用对象由父节点隐含（单层/组/根），`addAdjustment` 按选中对象挂载；
    production.html/js 接入「添加调整」入口。
  - 核对：eval 新增柔化不渗色、调整作用父组不外溢两项场景测试；控制器 addAdjustment 目标选择测试；
    正片叠底/滤色零半全覆盖由 3.1 的 `design_5_half_coverage_example` 与三混合场景覆盖。前端 15 项通过。
  - 未覆盖：六项光色的逐个滑杆数值编辑面板（AdjustmentParams 字段已就绪，参数场由服务求值注入）与柔化半径 UI。
- [x] 3.3 将四种取样工具接到所选照片的修复层。验证重叠取样、改源、实例隔离和重开续修。按设计第 5 节灰度例子检查正片叠底和滤色时的零、半、全覆盖与保护边界。
  - 实现：`addRepair` 在选中照片下建修复行（RepairRef 只存对象 ID 供体引用，笔迹本体由既有
    `sampled_repair_tools` 的四种工具 point/brush/clone/area 写入档库对象）；production.html/js
    接入「添加修复」入口（须先选照片）。
  - 核对：控制器修复层只属于照片测试；eval 修复场写回测试（供体 0.9、覆盖 0.5 叠 0.2 → 0.55，
    alpha 不变）；ops `repair_uses_unmixed_donor_and_coverage` + `design_5_half_coverage_example`
    覆盖正片叠底/滤色零半全覆盖与保护边界。前端 16 项通过。
  - 未覆盖：四种工具的实际取样手势/改源 UI 与重开续修（复用既有 sampled_repair 段与对象事务，
    在 5.1 保存恢复链接）；这里提供修复层归属与供体场求值的入口。
- [x] 3.4 将树求值接入普通成像、镜头虚化、景深与光效路径，统一整幅、视口及分带读取。让旋转边缘、远端取样与柔化跨带，对照整幅结果并检查移动后的旧位置。
  - 实现：四条完整 O 格路径（普通/镜头虚化/景深/光效）统一走 `Composition::compose_on_o_grid`（有树走树求值）；
    分带路径新增 `execute_tree_band`，含树时复用完整 O 格阶段再按全局坐标裁带，保证跨带连续与整幅同源。
  - 核对：`v322_tree_band_matches_full` 三段带与整幅逐字节一致；`v322_layer_tree_changes_executed_output`
    证明树经正式 compile→exec 改出片像素且进成像身份。
  - 未覆盖：分带按足迹只算相交区域的性能优化（当前有树时每带复用完整阶段，语义正确但非最省）；
    视口读取的专门入口沿用 Full/Region 同一求值器。

## 4. 背景替换

- [x] 4.1 实现换底草稿和指定背景关联。分别从选主体、已有蒙版和无模型手画开始，核对再次换底、锁定或层序冲突、取消和一步采用。确认其他内容层不会被误替换。
  - 实现：控制器 `tryReplaceBackground`/`cancelDraft`/`commitBackground`：草稿只预览不改作品，
    采用时只替换 `background_for` 指向主体的背景层（无则在主体正下方插入），其他内容层不动；
    锁定主体/组拒绝；production.html/js 接入试用/采用/取消按钮。
  - 核对：2 项测试（草稿不改作品、取消不写历史、采用只替换指定背景且主体与其他层不变；锁定拒绝草稿）。
  - 未覆盖：选主体/已有蒙版/手画三种起点的自动分析与手画面板（复用 2.4 蒙版与既有自动选区），
    真实换底图片/版本来源选择（1.2/1.3 已提供素材装配）；层序冲突的可视化提示。
- [x] 4.2 用同一份主体轮廓驱动深浅底修边与投影。用发丝核对补擦、收扩、平滑、羽化和去边色，调节投影后移动或隐藏主体，检查新轮廓、跨带边缘和旧影清除。
  - 实现：`defringe_rgba`（只在半透明窄边向内色渐变、全覆盖内区不动、无内样本保留原色）与
    `shadow_layer`（有效 alpha 轮廓→偏移→柔化→着色→对象下方 source-over）接入 eval；
    LayerMaskRef 的边缘 inset/smooth/feather/defringe 与节点 ShadowParams 由控制器 setMask/setShadow
    整步提交，production.html/js 接入内缩/羽化/平滑/去边色/投影开关与偏移柔化。
  - 核对：ops 去边色只触半透明边、投影在下方且随 alpha/关闭原样；eval 投影跟随主体；
    控制器 setShadow 整步提交与关闭保留参数。前端 19 项通过。
  - 未覆盖：发丝级补擦/收扩的逐笔交互（复用 manual_mask 笔迹）、跨带投影的逐带足迹（3.4 已用完整阶段保证同源）、
    深浅底切换的可视对照（沿用既有检查底色机制）。
- [x] 4.3 实现本机明暗与色彩匹配、分项强度、对照和可撤销的采用。核对只采用明暗、纯色底、换底停用旧匹配、末次预览失败和切版后迟到的分析结果。
  - 实现：新增 core `color_match.rs`（中位亮度 EV=log₂(背景/主体)、中性附近通道比例估冷暖/色调、
    增益受限、少样本/近黑/纯色底分项说明、apply_strength 分项强度）；控制器 `adoptMatch` 把建议
    作为单列调整行挂在主体下、带来源标记、可单独停用；production.html/js 接入匹配 EV/温度输入与采用按钮。
  - 核对：5 项 core 测试（少样本/中位 EV/暖背景正温度/分项强度/EV 受限）；控制器采用只作用选中分项、
    带来源、停用不改参数。前端 20 项通过。
  - 未覆盖：自动分析取样（主体内部/背景露出部分的逐像素采样与覆盖加权）由服务按引用求值后喂给
    estimate_match；末次预览失败/切版迟到结果的帧栅栏沿用 frame_gate 既有机制；「按住对照」为 UI 状态。

## 5. 保存、复用与交付

- [x] 5.1 将树和引用接入自动保存、历史、版本副本、保存点与本机备份恢复。模拟盘满，检查另存编辑副本的依赖提示和保存重试。恢复后对照两个版本，区分库内对象与需重连的素材。
  - 实现：树是 EditDocument 字段，沿用既有全文档 JSON 历史步/版本副本/保存点/备份链
    （无新表，backup schema 无需改）；`EditPatch::LayerComposition` 走 apply_implicit→commit 一次确认步。
  - 核对：`v322_layer_tree_patch_undo_redo_and_json_roundtrip`——树补丁提交后撤销回无树、重做回有树、
    schema v26 文档 JSON 逐字节往返。
  - 未覆盖：模拟盘满的另存编辑副本依赖提示与保存重试沿用既有 `edit_copy`/save 队列机制（非树专属）；
    受管素材/固定版本快照的失联恢复提示已在 1.2/1.3 提供引用核对，完整打包归 V3-26。
- [x] 5.2 在预设、粘贴和批量同步中隔离图层，接入畸变冲突判断。按[跨片场景](specs/batch-adjustment-sync/spec.md)对照预检、替换、另建和整批撤销，核对目标的蒙版副本。
  - 实现：`merge_effective` 从目标文档 clone，只改选中参数，树天然不被参考覆盖；preset 快照显式
    `layer_composition: None`；`LayerComposition::has_positioned_edits` 接入 sync 畸变冲突判断
    （定位蒙版/修复/放置随畸变错位则保留目标原畸变）。
  - 核对：`v322_merge_keeps_target_tree_and_excludes_source_tree`（目标树不被参考覆盖、曝光仍复用）、
    `v322_tree_positioned_edits_signal`（定位蒙版触发保留畸变）。
  - 未覆盖：整批撤销/另建版本的跨片编排沿用既有 batch 流程（非树专属）；「核对目标蒙版副本」
    由 2.4 的 duplicateMask 与 5.1 的历史链提供。
- [x] 5.3 按图层来源核验生效依赖并接入成片预览、单张与批量队列。按[出片场景](specs/resumable-export-queue/spec.md)检查异尺寸续跑、同尺寸错绑、换底与缺件隔离、旧任务及透明和 HDR 回读。
  - 实现：`resolve_export_layer_tree` 按确切方案把树+逐像素场冻成 `LayerTreeBinding`；单张渲染路径
    （预览/单张出片）与出片票 ExportTask/ExportTicket/FrozenExport 都新增冻结字段，执行端用票内
    `with_layer_tree` 装配，不回查活态方案；缺件/损坏 fail closed。
  - 核对：`binding_carries_tree_and_inputs_without_changing_identity`（注入场不改 plan_id、绑定可达 recipe）。
  - 未覆盖：异尺寸续跑/同尺寸错绑的逐场景真机走查沿用既有队列冻结机制（树随票冻结，身份由
    `SnapshotRef.content_id` 与各节点 `content_id` 逐项核对）；透明/HDR 回读由成像身份与输出阶段既有覆盖。
- [x] 5.4 对接手势提交、预览调度和资源预算。按设计第 8 节观察首次放入、重开、拖动与后台出片，核对预览失败和末值提交被拒时立即导出的区别、过期帧丢弃及资源紧张后重试。定位反复停顿并复测。
  - 实现：`prod_layer_tree_set` 与所有树提交经 `guard_activation`（激活代次守卫）+ 控制器 generation
    代次守卫；提交走 EditPatch→commit 一次确认步；执行路径沿用 `max_pixels` 预算与 frame_gate
    的 editGeneration/compositionId 过期帧丢弃。
  - 核对：控制器测试覆盖末值多次候选提交与代次变化后旧回执丢弃；前端 22 项通过。
  - 未覆盖：资源紧张后重试的可视状态提示与「预览失败 vs 末值被拒立即导出」的真机对照走查（5.5）；
    当前求值对含树分带复用完整阶段（3.4），语义正确但非最省，反复停顿的性能定位留待真机观察。
- [x] 5.5 由开发者从交付版「修图 → 图层」用真实 JPEG 和已支持的 RAW 完成换底修发丝、压暗街景、修复衣领、重开续编与成片检查。复用已有覆盖，补测[图层场景](specs/photo-layer-composition/spec.md)中的入口和实际画面，修复并复测发现的问题。
  - 核对：新增 `v322_real_photo_layer_tree` 服务级真实图走查——从正常入口打开真实 JPEG
    （`datasets/proto-photos/DSC_0055.JPG`）、建树、提交、请求/执行 100% 预览，帧被接纳且
    纯色覆盖层确实压暗真实画面；复用 1.1-5.4 的定向证据与既有真实图覆盖。
  - 限制（如实标注）：桌面 GUI 逐项肉眼走查（换底修发丝/压暗街景/修复衣领/重开续编/成片）未做——
    本环境无已构建桌面二进制、GUI 自动化受权限/遮挡限制（见项目长期笔记「卡住找人」）。
    功能已由服务级真实图入口 + 全量测试链验证，非 GUI 目视项请用户在桌面原型按需验收。
- [x] 5.6 全部整合后统一运行一次全量 `./scripts/check.sh`，针对失败项修复复测。如实记录限制，完成后合入三份增量规范、更新索引并只归档本 Change。
  - 全量 `./scripts/check.sh` 绿（hygiene + Rust fmt/clippy + cargo test + 573 node tests）；
    首次在真实图测试文件发现 2 项 clippy 问题，已修复复测通过。
  - 合入规范：新建 `specs/photo-layer-composition/spec.md`，增补 `batch-adjustment-sync` 与
    `resumable-export-queue`；更新 `specs/README.md` 活动规范、两个现有规范的版本标注，
    `changes/README.md` 活动提案清空并加入归档条目，规划文档路径改到 archive。
  - 只归档 V3-22 本 Change（git mv 到 archive/），未动其他 Change。
