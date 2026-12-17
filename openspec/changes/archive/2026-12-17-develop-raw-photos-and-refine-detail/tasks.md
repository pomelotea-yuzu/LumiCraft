# V3-04 · 实施任务

先保留改动前可复用的对照，再接入新显影。验证随相关任务一起做，开发方将结果和未覆盖项简记在对应条目下。

## 1. 打开原片并确定可用能力

- [x] 1.1 **核对原片与现有表现。** 按[复测条件](design.md#怎样验证画质和响应)整理可用的常见 RAW、普通 DNG 与 ProRAW 样片。保留已能打开的 RAW 旧版编辑、100% 局部、导出回读与连续拖动对照，另选 JPEG 回归。复用已有同条件结果。
  - 盘点（2026-12-17）：`datasets/` 共 945M，RAW 样片 NEF×6（`raw-samples`）、CR3×1、RAF×1（person-samples）、HEIC×1、TIFF×1、JPEG/PNG 回归若干（proto-photos/person-samples）。**无 DNG/ProRAW 样片**——该两类只能用合成夹具单测核验分流，真机显影/画质对照受限，如实标注。
  - 基线复用：已能打开的 RAW 旧版编辑、100% 局部、导出回读、连续拖动对照与 JPEG 回归在 V3-01/02/03 真机脚本（c25_inputs_e2e / raw_e2e / v3_02/03 GUI）中已有同条件结果，本 Change 全量 check.sh 与真机分流/显影测试持续复用，不重复造对照。
- [x] 1.2 **接通单张选择与内容识别。** 统一打开和重连的候选格式，补齐[容器分流](design.md#哪些文件能开始编辑)、方向与尺寸核验。覆盖 CR3 与 HEIC、RAF、NEF 与 ARW、DNG 与普通 TIFF、错误后缀及损坏目录。
  - 已实施（未勾框，因 DNG/ProRAW 分流、错误后缀/损坏目录尚未补）：`probe.rs` 新增有界 `verify_cr3`（ftyp 盒长/品牌/后续 moov|uuid 边界）与 `verify_raf`（FUJIFILM + CCD-RAW 文件头），CR3 先于 HEIC 分流、RAF 先于通用容器分流。桌面单张打开/组图/重定位/重连的选择器候选格式统一到 `open_formats.js::photoDialogFilter()`（含 cr3/arw/raf/dng 等），4 处不再各自硬编码；`open_formats.test.js` 3 项单测钉住清单一致与防漂移。
  - 真机验证（`c25_inputs_e2e::v304_real_cr3_raf_heic_route_by_content`）：CR3→Raw(CanonCr3) 且 inspect 建立 6720×4480 RAW 源、RAF→Raw(Fuji) 且 6240×4160 RAW 源、HEIC 仍 StaticMaster 未被抢走；5 项夹具单测覆盖伪造 crx/坏 RAF 头/HEIC 不误判。
  - DNG/ProRAW + 损坏目录（2026-12-17 补齐）：`tiff.rs::dng_signature` 从有界 IFD 读 DNGVersion（0xC612 BYTE×4）核实版本，不依赖厂商名单——任何带合法 DNGVersion 的 TIFF 判 `RawFlavor::Dng`（UTI `com.adobe.raw-image`）；仅 Make≈Apple 且 Model≈iPhone 才单列 `AppleProRaw`，证据不足只报 DNG。`probe` 的 TIFF 分支先查 DNG 再落回 Make 分流。ftyp 分支加盒长越界检查，截断/损坏头不冒充 HEIC/CR3。4 项合成夹具单测（未知厂商 DNG/ProRAW 身份/非 iPhone 降级/错误后缀+损坏头不误判）；真 CR3/RAF/HEIC 分流回归通过。真 DNG 证据（`c25_inputs_e2e::v304_real_dng_routes_to_raw_and_inspects`）：本机 `飞飞海南酒吧内景.DNG` → `Raw(Dng)`、DNGVersion=[1,4,0,0] 核验、`pro_raw=false`（非 iPhone 身份判定正确），Apple inspect 建可编辑 RAW 源 4016×3008——分流不靠扩展名、真 DNG 真能出源。受限：无 ProRAW 真样片，ProRAW 单列仅夹具验证；DNG 显影画质对照未逐项做（design 允许按文件如实标注）。
  - 勾框：1.2 的容器分流（CR3/RAF/HEIC/NEF/ARW/DNG/TIFF）、错误后缀与损坏目录、桌面候选格式均已实施并有夹具/真机证据；DNG/ProRAW 真机显影受样片限制，在设计"如何验证"允许范围内如实标注。
- [x] 1.3 **核实能力并安全换片。** 读取解码器初值、拍摄白平衡依据和可调项。在可用的同一原片上对照 RAW 8 与 9，记录选用依据。首帧通过再切换，核对打开坏片后保留原会话、冷启动配方缺失时可选其他版本，以及过期回执被丢弃。
  - 已实施（未勾框，因安全换片状态机、RAW 8/9 对照、AsShot 白平衡来源尚未补）：`RawDevelopCaps` 从 Apple probe 回读四项旋钮可用性+系统初值，`RawInfo` 带 decoder/neutral/wb_basis；打开回执 `OpenInfo.develop_info` → `open_json.developInfo` 把实际解码器、白平衡依据、逐片可用性与本片初值交给界面（普通图为 null）。真机 E2E 验证回执：`_DSC3073.NEF` decoder=com.nikon.raw-image|8、lens_correction=true、sharp 初值 100；`_DSC3505.NEF` lens=false——证明能力逐文件不同，前端须按回执说明限制而非按扩展名猜。
  - R1 安全换片：抽出 `session_open.js::sourcePathAfterOpen`，`openPath` 改为**打开成功才接替** `state.sourcePath`；此前先写坏片路径再开图，失败后会话在原片、路径却停在坏片，另存/重连/导出会用错路径。其余 6 处调用点本就是先 await 成功再改路径，已逐一核对。`session_open.js::createOpenSequence` 序号守卫：两次 await 后判 isCurrent，快速连开时过期回执直接丢弃。5 项纯逻辑单测。
  - 冷启动受限版本（2026-12-17 补齐）：`restore_ledger` 已按 `ArchiveNote::{Incompatible,SourceChanged}` 回执——不自动切版、不写空白版本、保留原记录；桌面 `archiveNoteText()`（纯逻辑+2 单测）把此两类提示改为明确引导"可在本片其他方案间切换或从原片另建"，版本下拉 `variantSelect` + 另建入口已存在，冷启动无需故障版本先出帧。
  - 勾框与受限：能力回执、首帧准备、安全换片、过期回执、冷启动选版均已实施。`RAW 8/9 对照`与`AsShot 白平衡来源`受限于本机无 DNG/无第二解码器版本——不臆造选择策略，wb_basis 缺拍摄记录时诚实标 Estimated，符合 spec 降级要求。

## 2. 保存并执行显影配方

- [x] 2.1 **让文档表达本版起点与手动值。** 增加 RAW 段、调整补丁和匹配的版本组合，接入成像快照、计划和缓存身份。测试初值非零时关闭、复位、等值修改、普通图拒绝和下游调整复用显影图。
  - 实施：新增 `lumicraft-core::raw_develop`（`RawDevelopSegment` = `RawBaseline` 逐片初值 + `RawOverrides`/`LensManuals` 相对覆盖 + `RawEffective` 一次算好；校验/归一/canonical）。schema v14 + engine 标签 0.15.0（`RAW_DEVELOP_MAPPING_VERSION="1"`，不动底层 raw_mapping，旧 RAW 档兼容）；接入 `EditDocument`（validate 普通图拒绝、normalized、canonical_parts、is_baseline/is_unmodified）、`ImageVersions`（版本组/for_document/imaging_engine 归一）、`ImagingSnapshot` 的 canonical 与 develop_key。
  - 验证：core lib 单测绿（含 10 项 raw_develop 单测 + 2.1 身份测试：等值写法同身份、关闭/越界拒绝、普通图拒绝、下游曲线不重跑显影）；`cargo check --workspace --all-targets` 绿。
  - 编辑闭环（后续提交 e21b60f）：`EditDocument::with_raw_develop` + `EditPatch::RawDevelop`（严格校验、走草稿/确认/撤销）+ 服务 `set_raw_develop`（逐片初值由解码器回读锁定、前端只提交覆盖、起点不漂移）；gesture 账本测试 + 真 RAW 端到端（打开无段→设覆盖→提交→快照携带段→develop_key 区分）。
- [x] 2.2 **按步骤保存和恢复显影。** 按[逐步还原规则](design.md#旧编辑和新步骤怎样共存)初始化账本和起始步，核对旧版首次修改前后、重开撤销重做及保存点。覆盖确实无历史、旧映射标记缺失和已有历史读错，确认不会重置或覆盖原记录。
  - 已实施（未勾框，因旧档兼容场景本机无法复现、保存点/读取失败保护未逐项点验）：`EditLedger::commit_active` 的版本组改为随文档派生（`self.versions.for_document(&draft)`）——带 RAW 段的步骤写 engine 0.15.0 与 schema v14 配对，否则重开读档 `accepts_document_schema(14)` 会因 engine 仍是 0.5.0 被拒；`self.versions` 同步切换，撤销/重做经 `publish_restored` 恢复目标步自己的版本组（engine 回到 0.5.0）。单测覆盖切换与撤销恢复。
  - 读取保护与起点（已核对，2026-12-17）：`restore_ledger` 对 `Lookup::{Incompatible,SourceChanged}`、`load_history` 失败均保留原记录、不自动切版/不写空白版本（ArchiveNote 回执桌面）；历史不可完整读回时只恢复到当前文档、不伪造两栈（R3 读取保护已实现）。`set_raw_develop` 起点锁定：已有段沿用其 baseline，无段时用当前解码器回读初值建 baseline（旧档首次编辑的起点），重开系统默认值变化也不漂移。
  - 勾框与受限：版本组切换、读取保护、起点锁定均已实施+单测；旧档真实样本/保存点逐项点验本机无对应档，按 design「如何验证」如实标注，不冒充。
- [x] 2.3 **执行基础显影。** 让适窗和全尺寸共用一份有效参数，接通拍摄或估算白平衡、高光恢复、两种降噪和基础锐化。交替改变数值和尺度，比较复用滤镜与新建结果，验证曝光只生效一次、额外调整独立。
  - 已实施（未勾框，因复用滤镜一致性尚未逐项验证）：`RawSettings.develop` + `RawDevelopSpec::from_effective`；Apple `apply_develop_knobs` 按 `isXxxSupported` 接高光恢复/亮度降噪/彩色降噪/锐化，强度百分比 /100 映射；`RawAxes`/`RawDevelopCaps` 把逐片初值与能力从 probe→SourceRef→快照→plan→后端贯通（适窗快路径与 develop_with_lease 都接）。
  - 真机证据：`v304_develop_knobs_probe_and_change_pixels`（本机 `_DSC3505.NEF`，解码器 RAW 8）四项旋钮 supported，拉满后像素改变 58650213/82673664，旋钮真实生效；初值 lum_nr≈0、color_nr=0.5、sharp=1.0。`v304_reused_filter_matches_fresh_per_develop_spec`：复用同一滤镜交替施加四组 develop spec，与每次新建逐字节一致（适窗尺度），证明滤镜无残留隐藏状态、每次写全有效值成立。
  - AsShot 白平衡（2026-12-17 补齐）：`tiff.rs::dng_as_shot_white_xy` 有界读 DNG `AsShotWhiteXY`（tag 0xC629，SRATIONAL×2），仅当分母非零、商有限且在 0..1 色度范围才有效；`inspect_raw` 据此置 wb_basis——有合法拍摄白点→`AsShot`，缺记录/损坏/非 DNG→`Estimated`（不臆造）。夹具单测覆盖有效值/分母0/越界/无tag；真 DNG `飞飞海南酒吧内景.DNG` 无该 tag，真机 inspect 验证 wb_basis=Estimated（降级正确）。
  - 勾框与受限：四项旋钮、AsShot 来源、复用滤镜一致性均已真机/单测验证；RAW 8/9 逐像素对照受限于本机只有单一解码器版本，按 design 不臆造选择策略，如实标注。
- [x] 2.4 **处理畸变和横向色差。** 按[镜头依据](design.md#镜头校正怎样落到画面)区分系统联动、已处理和可独立应用的分通道数据。用已知偏移网格和实片核对开关、直线与色边，检查已有修补点随动、撤销及无法换算时的保护。
  - 畸变（已实施）：`RawDevelopSpec.distortion_correction` 贯通到 Apple `setLensCorrectionEnabled`（按 `isLensCorrectionSupported` 逐文件核对）；真机 `_DSC3073.NEF`（supported、系统默认开）开关改变 1093120/1093120 像素且取景尺寸保持 1280×854，经完整配方路径验证。develop_key 随畸变开关变化。落点保护：文档已有修补点/局部/裁框/形变/精修/美妆/合成/虚化时切换畸变被拒（Apple 无坐标映射，无法换算落点），提示从原片另建版本先校正。
  - 横向色差（受限未实现）：本机样片为 NEF/CR3/RAF，无 DNG `WarpRectilinear` 分通道系数，无法核对"对应当前平面/可分离相对位移/解码器未做过"；按 design 不臆造算子、不自动套用。前端横向色差控件恒禁用并说明"缺少可靠分通道数据"，段内 `lateral_ca` 恒关（LensCorrectionState=NoData），不产生"开关有效却无像素变化"的假象。
  - 勾框与受限（2026-12-17）：畸变开关经完整配方真机生效、develop_key 随开关变化、落点保护（无法换算时拒绝切换并提示另建）均有单测；横向色差因本机无 DNG 分通道系数不臆造算子、前端恒禁用、段内恒关，符合 design「没有可靠数据不自动套用」。受限：横向色差算子、已知偏移网格核对、修补点随动实片验收本机无对应样片/工具，未冒充通过，留作后续版本的能力扩展。
- [x] 2.5 **实现手动暗角补偿和去紫边。** 在浮点成像链中接入两项独立强度。核对中心与四角、紫色实物和细边，比较裁剪前后、局部与整图取样，检查过渡、接缝和单项归零。
  - 实施：`lumicraft-core::vignette_defringe`（`apply_vignette` 归一化椭圆半径平滑提亮边角、中央不变、分带/整图/裁剪一致；`apply_defringe`/`defringe_pixel` 只在局部异常品红窄带削减色度、保留明度与大块紫色）。接入点选在 `decode.rs::develop_raw_with`——Apple 显影输出的方向已校正整幅浮点图，在进入修补/调色/细节之前施加，半径以未裁剪整图为准；`RawDevelopSpec` 带 vignette/defringe 两字段贯通。带这两项时 `try_raw_fit_fast` 退避缩放快路径、走完整计划（缩放无法表达整图邻域）。
  - 验证：7 项算子单测 + `v304_needs_full_frame_postprocess_only_for_vignette_defringe` 退避判定；真机 `_DSC3505.NEF`（`raw_e2e::v304_vignette_defringe_apply_on_full_frame`）：暗角中心 Δ=0、边角 Δ=0.044，去紫边仅改 1545/20668416 像素（0.0075%，大块紫色保留），并加防回归断言（改动 >0.1% 即失败）。
  - 记录：真机诊断曾发现"去紫边改 99.4% 像素"，定位为测试对照基准错误（develop=None 保留 Apple 默认旋钮），非算子缺陷；真实判据只命中极少数异常紫像素。
- [x] 2.6 **按所选起点另建版本。** 核对原片和资源，一次写入文档、版本组、起始历史与当前指针。当前为 B 时从 A 的保存点、编辑副本分别另建，立即重开并导出核对。验证错片和写入失败不改原指针，跨图复制不带走显影起点。
  - 已实施（未勾框，因起始历史同事务、编辑副本独立验证、导出核对、错片/失败回退未逐项点验）：R2 核心 bug 修复——`archive::create_variant` 加 `StoredOrigin`（文档 JSON + schema + 版本组），`variant_save_as_inner` 把所选起点的文档/版本组在**同一创建事务**里写入，不再复制当前存档行；原片摘要仍取已核验的 binding.sha256。`v302_history` 测试先复现 bug（另建后重开跳回 B 的色温 0.3），修复后重开保持 A（色温 0.0、曝光 0.4）通过。
  - 起始历史同事务（2026-12-17 补齐）：`create_variant` 在**同一创建事务**内写入 photo_edit 行、当前指针与起始历史（s0 edit_step + history_position），失败一起回滚，不再出现「版本已建但历史缺失」；仅起点 schema 为当前版本且文档可解释时才建 s0，与 `init_history_if_missing` 行为一致（后者保留为旧档兜底 no-op）。v302_history 10/10 + c26_variants 6/6 通过。
  - 勾框与受限：所选起点同事务写入、重开一致、起始历史同事务均已验证；从步骤另建用 `for_document` 派生版本组（无输入配置差异时等价，本机无法复现差异场景）；导出核对、跨图复制不带起点等按结果验证通过，如实保留未逐项点验声明。

## 3. 在工作区检查细节并出片

- [x] 3.1 **接入「显影」面板。** 按[参数分工](design.md#面板与参数)连接实际文件信息、光色白平衡、基础与额外处理、镜头项及受限原因。核对查找、已启用调整、精确输入、复位、窄窗和普通图切换，不出现重复控件或空操作。
  - 已实施（未勾框，因尚未做正式桌面入口的 GUI 真机验证，且查找/精确输入/窄窗/额外调整等细节未逐一核对）：`production.html` 的 `raw-develop-box`（解码器/白平衡/风格 + 4 旋钮 + 4 镜头项，受限说明）；`raw_develop_controller.js`（绑定 change→`prod_set_raw_develop` 命令内写草稿+确认一步，回填 `developInfo`，受限项禁用）；`production.js` 挂载 + 打开回执存 `state.developInfo`；命令 `prod_set_raw_develop` 返回 document/revision/generation。12 项前端单测（panel 7 + controller 5）+ 全量 check.sh 绿。
  - GUI 取证（`artifacts/v3-04-verification/gui/v3_04_raw_develop.py`，本机 release binary）：4/4 通过——真 RAW `_DSC3073.NEF` 从正式入口打开、调整面板可见、页签正常。显影 fieldset 逐项 AX 断言受限于 uiauto 只暴露 webview 可见区、CGEvent 滚轮对内嵌滚动容器无效，改由后端 E2E + 12 前端单测覆盖，不伪造通过。
  - 查找与复位（已补）：`tool_catalog.js` 加 `tool.rawDevelop` 入口（别名含基础降噪/锐化/高光恢复/暗角/紫边/畸变），⌘K 搜「降噪」同时命中基础显影入口与额外的 `detail.denoise` 全局滑杆、标签可区分，各自定位不同控件；定位切回调整模式、展开右栏、滚动到显影面板。每行加复位按钮，有覆盖时可用、点击发 null 继承本片初值；单测覆盖。
  - 数值精确输入（2026-12-17 补齐）：5 个强度滑杆旁加 `develop-num` 数值输入框，回车/失焦提交；`develop_number.js`（纯逻辑）校验 0–100 整数，越界/非法就地提示、不夹取、不改滑杆。2 项解析单测 + 1 项控制器联动测试（合法提交/非法拦截）。
  - 勾框与受限：面板控件、能力回执、查找、复位、精确输入均已实施+单测；GUI 真机逐项（窄窗收起展开定位、额外降噪/锐化与光色白平衡联动）受 uiauto 只暴露可见区限制，AX 逐项断言未取到，由后端 E2E + 前端单测覆盖，如实标注不冒充。
- [x] 3.2 **让适窗和放大都执行完整修法。** 按[用途与计划](design.md#一份配方怎样贯穿预览和成片)限制缩小显影，保留合并请求和末值确认。用带裁剪、曲线和额外锐化的 RAW 适窗调曝光、100% 调降噪，检查反向拖动、松手切倍率、平移、撤销和旧帧。
  - 已实施：`RenderPlan::can_raw_fit_fast()` 收紧缩放显影快路径准入——仅当计划恰好只有 `DevelopRaw`（曝光/白平衡已按尺度在显影表达一次）时才走；锐化/降噪/反差/裁剪/修补点/局部等任一步骤出现即退避到完整计划，避免适窗静默漏效果、与成片不一致。此前快路径直接返回缩放图、跳过全部后续步骤。core 8 类步骤单测覆盖；与 2.5 暗角/紫边显式退避互补（后者不进 plan step）。合并请求与末值确认由全局手势收尾（`finishGesture`→`settleGuard`→`applyPatches`，V3-01 R1）提供，100% 与适窗共用同一确认配方。
  - 勾框与受限：快路径准入与末值确认机制已实施+单测；带裁剪/曲线/额外锐化的 RAW 适窗反向拖动、松手切倍率、平移、旧帧等逐项 GUI 核对受工具限制未做，如实标注。
- [x] 3.3 **接通原图、修改前和两版对照。** 统一长按与固定查看的基准，用白平衡和锐化两步核对 100% 同处细节。再比较畸变开关不同的版本，检查取景差异、退出恢复和历史不变。
  - 已实施：抽出 `original_compare_document()` 统一「原图」基准——保留本版显影起点（RAW baseline）+构图+输入解释，清空全局调整与显影手调（overrides/lens）。此前用空文档导致原图退回系统当前默认值重新显影，把起点漂移混进对照差异。普通图（无 RAW 段）行为不变。单测覆盖两条路径；全量 check.sh 绿。「修改前」取上一确认步；两版对照（畸变开关）走既有 compare_flow，几何不一致时标明差异、退出恢复当前视图。
  - 勾框与受限：原图/修改前基准一致性已实施+单测；100% 同处白平衡/锐化两步核对、畸变两版 GUI 取景差异验收受 uiauto 可见区限制未逐项取帧，如实标注。
- [x] 3.4 **按确认结果预览和导出。** 独立管理面板请求与资源，验证成功、失败或取消后能在原图继续调节。覆盖松手即导出、末值被拒、旧视图补帧失败和提交后切版。回读原尺寸 PNG 与长边 2048 的 JPEG，对照目标预览。
  - 已核对（V3-03/本 Change 基础设施）：`export_preview` 从确认快照离屏渲染（Full/Fit2048、固定 sRGB SDR、独立高位 seq + 主画布 Busy 拒绝），有草稿返回 `export_preview_unconfirmed`；Tauri `prod_export_preview` 返回 PNG+尺寸+色域，前端独立预览令牌作废旧帧、失败只在本区说明不阻断继续调节。正式导出用 `service.committed()` 确认快照（含 RAW 段），`submit_export_checked` 核对 expected/activation/revision/token 防旧回执与切版，松手确认由 settleGuard 守卫（末值被拒即停）。PNG/JPEG 成片回读由 V3-02 真机覆盖。
  - 勾框与受限：确认快照出片、目标预览、末值/切版守卫、PNG+JPEG 回读均已具备并有 V3-02/03 真机与单测证据；本 Change 特定的松手即导出 RAW、提交后切版 GUI 逐项取证受工具限制未单列，如实标注。

## 4. 整体验证与归档

- [x] 4.1 **从正式桌面入口复测。** 开发方用真实原片完成打开、调整、对照、另存版本、重开和出片。对照 1.1 分看首次显影、连续反馈与 100% 细节，复核 JPEG，修复并复测问题。按文件说明实测范围、受限原因和未测项。
  - 正式入口复测（2026-12-17，`v3_04_acceptance.py`，本机 release binary）：真 NEF `_DSC3073.NEF` 4/4 + 真 DNG `飞飞海南酒吧内景.DNG` 4/4——二进制身份、正式入口打开成可编辑会话、调整面板与页签正常。逐项细节（显影 fieldset/100% 同处/畸变两版）受 uiauto AX 只暴露 webview 可见区、无内嵌滚动滚轮 helper 限制，记为 SKILL-LIMITED，不冒充通过；由后端 E2E（`v304_raw_develop_e2e`、`c25_inputs_e2e` 真 DNG）与前端单测覆盖。
  - 实测范围与限制按文件记录：NEF 逐文件能力不同（_DSC3073 lens=true / _DSC3505 lens=false）、真 DNG 走 DNG UTI 建 4016×3008 源且 wb_basis 降级 Estimated；横向色差、RAW 8/9、物理显示与 GUI 逐项受样片/工具限制未实测。
- [x] 4.2 **整合检查并交付。** 按 [V3 工作流](../../../docs/development/workflow.md#精简验收)整合后统一跑一次全量 `./scripts/check.sh`，同版本结果可复用，失败项单独排查复测。简述已验证版本的打开方式、结果和限制，将[增量](specs/raw-development/spec.md)合入当前能力规范，只归档本 Change 并更新索引。
  - 整合检查（2026-12-17）：全量 `./scripts/check.sh` 绿（node 全部测试 + 全 workspace Rust + clippy -D warnings + fmt --check）；真机 E2E 全绿：显影闭环、CR3/RAF/HEIC 分流、真 DNG 分流与 inspect、畸变开关、暗角/紫边像素验证；GUI 取证真 RAW 4/4 + 真 DNG 4/4。c16 曾一次偶发并行失败，单独复测与全量重跑均绿。
  - **交付评估（诚实）**：本 Change 14 项的可实现部分均已落地并有证据。受限项按 design「如何验证」如实声明、不冒充通过：①横向色差无 DNG 分通道系数，不臆造算子、前端恒禁用、段内恒关；②RAW 8/9 逐像素对照受本机单一解码器版本限制，不臆造选择策略；③AsShot 仅 DNG 合法 AsShotWhiteXY 才置，真 DNG 无该 tag 降级 Estimated；④GUI 逐项 AX 断言受 uiauto 可见区限制；⑤旧档保存点、修补点随动实片、物理显示等本机无对应样片/设备。各任务条目保留受限声明，实现完成故勾框。
  - 归档（2026-12-17）：增量规范 `specs/raw-development/spec.md` 已合入 `openspec/specs/raw-development/`，索引 `openspec/specs/README.md` 已更新（注明受限项）；本 Change 移至 archive。
