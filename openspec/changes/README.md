# LumiCraft V3 · Change 索引

只收录 V3 的 Change。按[开发流程](../../docs/development/workflow.md)在轮到具体需求时编写提案。

## 活动提案

（暂无）

## 已归档

- [V3-21 · 景深与动态模糊](archive/2026-12-21-refine-depth-of-field-and-motion-blur/proposal.md) · 查看深度并点焦，手工修正前后景、保护清晰区域。没有深度也能局部虚化，方向与径向拖影可独立调整。新段 schema v25 / engine 0.27.0，预览与出片逐字节同源。全量 check 绿（539 node + Rust + clippy + fmt + hygiene）。真机 GUI 逐项走查、按住对照（不增历史）、笔迹/保护画布交互与 Metal 专用算子未在本轮完成，如实标注见[任务](archive/2026-12-21-refine-depth-of-field-and-motion-blur/tasks.md)。

- [V3-20 · 参考调色与创意风格](archive/2026-12-20-match-reference-colors-and-apply-creative-styles/proposal.md) · 并排看只读参考图、取色，按需本机匹配明暗/色调/饱和度并逐项采用；补齐可换序调色（渐变映射/双色调/选择性留色/分区染色/胶片色调）与固定序光效（褪色/暗角/光斑/漏光/局部光照/柔焦/辉光/颗粒）。新段 schema v24 / engine 0.26.0，预览与出片同源；v6 按项补丁与预设/同步复用，生效范围纳入出片依赖。全量 check 绿（534 node + Rust + clippy + fmt + hygiene）；真机 GUI 走查、控件完整 DOM 接线、逐像素皮肤保护与故障注入未做，如实标注见[任务](archive/2026-12-20-match-reference-colors-and-apply-creative-styles/tasks.md#实际覆盖与限制如实标注)。
- [V3-19 · 单张 HDR](archive/2026-12-20-deliver-single-photo-hdr/proposal.md) · 支持 PQ HEIC 和 Apple／ISO 增益图读取、按版本编辑超白高光与切换 HDR／SDR。桌面已走通 HDR HEIC 导出并独立确认 10 位 BT.2100 PQ；ISO JPEG／HEIC 阶梯、HDR 转 SDR 局部与 PNG 回读、重开续跑已核对。原生 EDR 帧已接入，实机桌面本次呈现 SDR 模拟。详见[任务](archive/2026-12-20-deliver-single-photo-hdr/tasks.md#归档后补完与复测)。

- [V3-18 · 六种格式与输出预览](archive/2026-12-20-expand-sdr-export/proposal.md) · 六种 SDR 成片按目标尺寸、色彩、背景、输出锐化和文字水印逐行预览，PNG 支持 16 位。导出前核对文件计划，接纳后按冻结规格和原队列逐行续跑。已补测透明 PNG、选片与命名组图出片的桌面流程、16 位 P3 回读及发布断点。其余验证范围见[任务](archive/2026-12-20-expand-sdr-export/tasks.md#归档后的补齐与复测)。

- [V3-17 · 液化、脸形与身形](archive/2026-12-20-refine-liquify-and-portrait-shaping/proposal.md) · 自由液化可冻结和局部恢复，脸形与身形按人、按部位微调。两组独立开关，蒙版、笔迹和修复随形变与构图对齐。新增段按稳定笔迹/人物/部位 ID 存版本，旧形变槽原位兼容；形变在构图前按同一映射求值、预览与出片共用配方。核心求值、事务、同步隔离、备份恢复与冻结出片已取证。Release 桌面版已复测 JPEG 和 RAW 液化、翻转续画、冻结恢复、双人选人及肢段标定、重开出片和 720 点窄窗。真实遮挡合照与快捷键的验证范围见[任务](archive/2026-12-20-refine-liquify-and-portrait-shaping/tasks.md#4-开发者走查与收尾)。

- [V3-16 · 五官细节、头发与妆容](archive/2026-12-19-refine-portrait-features-hair-and-makeup/proposal.md) · 按人和部位确认覆盖，独立处理左右眼、唇纹、牙齿、头发及妆容。支持手绘和保护，以及按版本续修和出片。新增段按稳定项 ID 存版本，默认旁路、未确认范围待设置不影响出片，已确认依赖失联时整项受阻；核心求值、绑定、同步隔离、备份恢复与 fail-closed 已取证。自动候选派生与真机 GUI 逐项走查未在本轮完成，如实标注见[交接](archive/2026-12-19-refine-portrait-features-hair-and-makeup/HANDOFF.md)与[任务](archive/2026-12-19-refine-portrait-features-hair-and-makeup/tasks.md)。

- [V3-15 · 人像肤质、肤色与光影](archive/2026-12-19-refine-portrait-skin-and-light/proposal.md) · 逐人确认皮肤与子区范围，分别调节肤质/肤色/光影并单项停用复位；供体足迹越界 fail closed，快速精修需主动确认，连续拖动松手落一步。新增文档段按稳定条目 ID 存版本，旧精修槽兼容；强度可逐版本同步但不带人物/范围身份，照片专属肤色保护不跨图。核心求值、服务往返、同步隔离、备份恢复与冻结出片已取证；真机 GUI 自动化受 WebView 控件 AX 可见性限制，保留截图与脚本供肉眼验收，详见[交接](archive/2026-12-19-refine-portrait-skin-and-light/HANDOFF.md)与[任务](archive/2026-12-19-refine-portrait-skin-and-light/tasks.md)。

- [FIX09 · 自动蒙版与批量同步修复](archive/2026-12-19-fix-automatic-masks-and-batch-sync/proposal.md) · 补上逐图预览、冲突替换和另建版本。同批重试需再确认，重开后可撤销最近有写入的一批。修复自动选区、保护与修复借用的成像依赖。已接通采用前覆盖对照、纯浏览参考、多版本目标及跨图取点，验证了 JPEG 与 RAW 上的蒙版效果。已执行的测试和仍待补齐的场景见[原任务](archive/2026-12-19-fix-automatic-masks-and-batch-sync/tasks.md)。

- [V3-14 · 自动选区与人物分区](archive/2026-12-18-select-objects-and-people/proposal.md) · 在命名蒙版中选择主体、背景、天空、物体、深度或人物部位，保留人工修边与保护，批量同步时逐张重新匹配。行为规范合入 [自动选区与人物分区](../specs/automatic-masks-and-person-parts/spec.md) 与 [批量同步调整](../specs/batch-adjustment-sync/spec.md)。归档时的验证见[原任务](archive/2026-12-18-select-objects-and-people/tasks.md)。归档后复查发现的成像、人物定位与同步问题由 FIX09 跟进。

- [UI05 后续 · 桌面控件细化](archive/2026-12-18-polish-desktop-controls/proposal.md) · 平整光色滑块、直方图刻度和统一缩放条，选片左侧滤镜与顶部按钮分组，窄窗导出先呈现基础设置，任务完成后显示结果。验证明暗、RAW 筛选与配对及真实出片，其余按钮走查记录于 [review.md](archive/2026-12-18-polish-desktop-controls/review.md)。

- [UI05 · 桌面工作区与视觉系统重构](archive/2026-12-18-consolidate-desktop-ui/proposal.md) · 亮暗两套配色切到暖金体系并统一文本框/浮层可读性；顶栏加选片/修图工作区导航；右栏改为八类工具竖栏（光色/显影/构图/局部/人像/修复/风格/图层，映射既有控制器，id 与绑定保留）；选片加左侧来源与筛选栏；导出改设置/预览两列分栏并修复预览与操作区重叠出界；移除光色三个双轴圆盘，六项参数保留独立滑杆与旧值。行为规范合入 [桌面工作区与界面](../specs/desktop-ui-consistency/spec.md)。全量门禁绿（417 node + Rust + clippy + fmt + hygiene）；真机亮暗两版走通启动/修图/导出两列与竖栏，HTTP 环境核对 1280/940/800/680 窄窗不重叠。未覆盖：独立来源左栏的命名组图列表、修图画布上下沿重排（视口敏感，保守保留浮动条）、亮暗全界面×状态×尺寸表逐格、键盘焦点矩阵与旧隔离库版本兼容逐项、导出实际提交与任务停止/重试全流程——由既有控制器与分段真机覆盖并如实标注，详见[任务](archive/2026-12-18-consolidate-desktop-ui/tasks.md)。

- [V3-13 · 本机模型与辅助选片](archive/2026-12-18-manage-local-models-and-assist-photo-culling/proposal.md) · 选定范围后可检查相似照片、清晰度、闭眼和过曝。提示可进入单张或并排复核，支持 100% 原片查看及改标撤回。模型页查看离线能力并安装模型，已安装天空模型重开后可用。真机核对选片、比较、模型页及亮暗窄窗，核心安装和推理走查通过。公网下载成功和原生文件选择器导入仍有取证缺口，见[任务](archive/2026-12-18-manage-local-models-and-assist-photo-culling/tasks.md)。

- [V3-12 · 取样修复与消除](archive/2026-12-18-add-sampled-repair-and-removal/proposal.md) · 已交付核心能力。在「修复」用点修、修复画笔、仿制图章和区域修补共用本机取样清理瑕疵；每处可换源、限定目标与保护、检查与撤回，按列表顺序从修复前画面合成，旧圆点按原算法兼容，随版本保存与冻结出片。行为规范合入 [取样修复与消除](../specs/sampled-repair/spec.md)，并增补 [批量同步调整](../specs/batch-adjustment-sync/spec.md)。全量门禁绿（412 node + Rust + clippy + fmt + hygiene）；核心求值像素夹具 8 项、服务往返 2 项、快路绕行与同步排除均覆盖。真机 GUI 15/15（合成夹具 + 真实 JPEG，四工具落点/形状/锚点/存档/启停/删除/隐藏标记/重开续编/真照片落点，见 `artifacts/v3-12-verification/gui/gui-report.json`，走查中发现并修复两处前端缺陷）。未覆盖：RAW 全流程、连续笔迹/区域套索/锚点拖动的逐帧取证、慢路径定量实测——由单测与服务集成覆盖并如实标注，详见[任务](archive/2026-12-18-add-sampled-repair-and-removal/tasks.md)。

- [V3-11 · 手动选区与局部调整](archive/2026-12-18-build-manual-masks-and-local-adjustments/proposal.md) · 已交付。在「局部」新建并命名蒙版，用套索、画笔、线性/径向渐变、颜色/亮度范围建立可独立组合的组成区，以彩色叠加/黑白/隐藏覆盖检查软边，羽化、内缩、外扩、平滑与人工补擦；蒙版内改六项局部光色、单 LUT 可限定到蒙版；固定范围覆盖按源身份校验、改显影后仍可续用；排队后改蒙版重开按冻结修订出片。行为规范合入 [手动蒙版与局部调整](../specs/manual-masks-and-local-adjustments/spec.md)，并增补 [批量同步调整](../specs/batch-adjustment-sync/spec.md) 与 [个人预设与 LUT](../specs/personal-styles/spec.md)。全量门禁绿（395 node + Rust + clippy + fmt + hygiene）；真机：入口 8/8、画布绘制 13/13、覆盖显示 6/6、范围候选 8/8、RAW 全流程 7/7（真 ARW 绘制→导出 9504×6336 可解码）。压感按设备可用性未提供，详见[任务](archive/2026-12-18-build-manual-masks-and-local-adjustments/tasks.md)。

- [V3-10 · 批量同步与导出队列](archive/2026-12-18-sync-adjustments-and-queue-exports/proposal.md) · 已交付。从选片、筛选结果或命名组图按参考版本逐项同步光色/胶片/LUT/RAW 手动显影/构图，冲突默认跳过可替换或另建版本，写入后可整批撤销；JPEG/PNG 按确认清单与命名编号后台出片，可停止、仅重试未完成项，重开后列出未完成队列并手动继续。行为规范合入 [批量同步调整](../specs/batch-adjustment-sync/spec.md) 与 [可继续的导出队列](../specs/resumable-export-queue/spec.md)。全量门禁绿（356 node + Rust + clippy + fmt + hygiene）；EXIF 四项白名单写回与回读已接通，几何异尺寸比例换算与 G 网格映射已实现，发布用全文件摘要；真机入口 11/11，剩余受限项如实标注见[任务](archive/2026-12-18-sync-adjustments-and-queue-exports/tasks.md)。

- [V3-09 · 个人预设与 LUT](archive/2026-12-17-import-personal-presets-and-luts/proposal.md) · 已交付。导入 Lightroom 显影预设（`.lrtemplate`／可识别的 `.xmp`，文件级拒绝逐片 XMP、禁 DTD）和 3D `.cube`，从风格目录在当前照片试套、按项应用或另存个人预设；预检与确认共用同一合并结果、两类试套共用单调意图序列，LUT 可比较 sRGB/P3 与线性输入解释、强度 0 有效，失联以标注的无 LUT 配方打开并按摘要重连。行为规范合入 [个人预设与 LUT](../specs/personal-styles/spec.md)。全量门禁绿，真机 9/10（文件对话框 AX 受限如实标注），限制见[交接](archive/2026-12-17-import-personal-presets-and-luts/HANDOFF.md)。

- [V3-08 · 光色工具与查找](archive/2026-12-17-complete-light-and-color-tools/proposal.md) · 已交付。同一「光色」面板查看亮度/RGB 直方图与黑白端点、调明度/RGB 曲线、八色域与可取样自定义分色、四区分级与黑白混色；组开关保留值、停用值不进成像身份，全局调色默认无肤色保护。新增光色段 schema v16 / engine 0.17.0，帧协议升 v4 携直方图；工具查找按作用域定位、裁剪草稿三选决策、常用/最近/已调整与快捷键偏好。行为规范合入 [全局光影与调色](../specs/global-light-and-color/spec.md) 与 [单张修图工作区](../specs/photo-editing-workspace/spec.md)。真机入口 7/7（4 项自动通过 + 3 项如实标注人工/受限：折叠组落在窗口视口外无法 AX 展开、数值框与画布取色 AX 取证受限），由核心/配方/前端单测覆盖，见[任务](archive/2026-12-17-complete-light-and-color-tools/tasks.md)。
- [V3-07 · 裁剪与几何](archive/2026-12-17-refine-crop-and-geometry/proposal.md) · 已交付。同一工具内拉直、翻转、双轴透视、长宽/缩放/位移与裁框，裁切或保留空白；整次构图一份草稿只在完成时确认一步，取消恢复进工具前取景；同一构图贯穿适窗/倍率/100%/导出与落点，改构图不改显影键。档库升到 v15。行为规范合入 [照片裁剪与几何](../specs/photo-framing/spec.md)；真机 11/11（10 通过 + 1 项如实受限）与限制见[交接](archive/2026-12-17-refine-crop-and-geometry/HANDOFF.md)。

- [V3-06 · 筛选、比较与组图](archive/2026-12-17-filter-compare-and-curate-photo-sets/proposal.md) · 已交付。当前来源内查找/组合筛选/排序与网格大图、四态持久标记与整批撤回、纯浏览固定参考多图比较与独立/联动取景、命名组图跨来源编排与版本引用、从成员精修返回与原片重连。档库升到 v13。行为规范合入 [文件夹选片与双格式照片](../specs/folder-photo-workspace/spec.md) 与 [命名组图](../specs/photo-set-curation/spec.md)；真机 14/14 与限制见[任务](archive/2026-12-17-filter-compare-and-curate-photo-sets/tasks.md)。

- [V3-05 · 文件夹与双格式](archive/2026-12-17-browse-folders-and-pair-raw-jpeg/proposal.md) · 已交付。从文件夹/多选进入纯浏览选片再按需进修图，补齐静态 WebP/AVIF 输入，真实同拍 RAW+JPEG 按拍摄时间/机身合并并共享标记、独立续修、临时查看直出，最近使用与目录重连按内容身份接回。行为规范汇入 [文件夹选片与双格式照片](../specs/folder-photo-workspace/spec.md) 与 [编辑存档保护](../specs/edit-archive-protection/spec.md)；真机走查与限制见[任务](archive/2026-12-17-browse-folders-and-pair-raw-jpeg/tasks.md)。

- [V3-04 · RAW 显影与细节](archive/2026-12-17-develop-raw-photos-and-refine-detail/proposal.md) · 已交付。按文件核实 Apple 基础显影，在 100% 下检查降噪、锐化与镜头校正，按版本续修和出片。行为已汇入 [RAW 显影与细节](../specs/raw-development/spec.md)，实测范围与限制见[任务](archive/2026-12-17-develop-raw-photos-and-refine-detail/tasks.md)。
- [V3-03 · 新版修图工作区与色彩显示](archive/2026-12-16-build-editing-workspace-and-sdr-display/proposal.md) · 已交付：正式入口直接续修、分类/⌘K 查找/已启用调整共用一份工具目录且查找不应用效果、全局滑杆数值输入（越界不替用户提交）、窄窗收纳与专注查看、适窗/100%/指定倍率与指针锚点缩放（`RenderTarget::Scaled`）、原图/修改前/版本并排与同图分割对照、按版本保存无声明 JPEG 的输入配置、P3/sRGB 双目标出帧与帧门禁、超白阶梯只在工作图保留到送显末端、sRGB 单张成片预览。全量门禁绿（270 node 测试 + workspace Rust + clippy + fmt + hygiene），真机六套全绿（V3-03 主 19/19、分割 8/8、倍率 9/9、工作区 9/9、数值 8/8、V3-02 回归 20/20）。行为规范已汇入[单张修图工作区](../specs/photo-editing-workspace/spec.md)与[广色域 SDR 显示](../specs/sdr-color-display/spec.md)。物理广色域屏、同像素比例双屏换屏与 HDR 屏幕亮度段本机无设备未实测，按 design 允许如实标注，留待 Change 19；限制记于[任务](archive/2026-12-16-build-editing-workspace-and-sdr-display/tasks.md)。
- [V3-02 · 版本、保存与升级保护](archive/2026-12-16-protect-photo-versions-and-saves/proposal.md) · 已交付：档库 v11 持久历史与命名保存点（重开保留撤销/重做、回到已离开近期栈的保存点）、历史 GC、只读预览与从步骤另建版本、版本比较选侧、保存状态与异常退出恢复列表、`.lcedit` 单版本副本、单文件重连、自动轮换备份，以及升级前整库保护/副本迁移与可回退切库。真机 GUI 从正常入口用真实 JPEG/RAW 走通 20/20（`artifacts/v3-02-verification/gui/v3_02_acceptance.py`），全量门禁绿（237 node 测试）。行为规范已汇入[照片版本与历史](../specs/photo-version-history/spec.md)与[编辑存档保护](../specs/edit-archive-protection/spec.md)。强杀断点矩阵、对象提交/同步写路径的历史及写盘重叠计时对照尚未逐项点验，限制记于[任务](archive/2026-12-16-protect-photo-versions-and-saves/tasks.md)。
- [V3-01 · 让曝光预览跟上滑杆](archive/2026-12-15-improve-interactive-exposure-preview/proposal.md) · 已交付：曝光前底图复用 + 适窗底图缓存（JPEG 连续改 EV 418.8→11.6ms，−97%）+ RAW 视口出图 + 单线程复用 filter/context（307→18.3ms，−94%）+ 预览后台化 + 松手末值守卫，逐字节等价、切图隔离，真机 GUI JPEG 12/12 + RAW 13/13、门禁全绿；sRGB 编码并行化后端到端 JPEG 9ms / RAW 21ms，**连续拖曝光 30fps 达标**（长尾仅首帧建会话与切 100%）。行为规范已汇入[能力规范](../specs/interactive-exposure-preview/spec.md)。首帧建会话/单线程串行等限制记于[任务](archive/2026-12-15-improve-interactive-exposure-preview/tasks.md)。
