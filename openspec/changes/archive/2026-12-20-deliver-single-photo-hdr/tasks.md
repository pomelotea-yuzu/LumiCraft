# V3-19 · 实施任务

> 完成口径（2026-12-20）：按内聚能力块实施并提交；全量 `./scripts/check.sh` 绿（509 node + Rust 全测 + clippy + fmt + hygiene）。真机证据集中在 `artifacts/v3-19-verification/`（`probe/` 能力探针、`gui/` 正常入口 AX 走查）。
>
> **归档后补齐（同日）**：发现 HDR 高光只到核心层、服务层 `EditPatch`／Tauri `PatchReq`／前端控件整条编辑入口未接；补 `EditPatch::Hdr`（前端只提交高光意图，冻结解释由服务层继承）、`hdr_panel.js`／`hdr_controls.js`（滑杆/开关/复位，复用统一手势确认）、生产页接线（HDR 折叠组默认展开、HDR/SDR 查看条接 `hdr_view` 状态机与 `edr_controller`）；补 `submit_export` 单张路径的 HDR 源校验（原先 SDR 源可冒充 HDR 成片）。新增服务层真机端到端 `tests/v319_hdr_entry_walkthrough.rs`（打开真实 HEIC→绑定解释→高光补丁→导出 PQ HEIC→回读，5 项含受限预算/写盘故障/取消恢复三条故障注入）。GUI 走查脚本 `gui/v319_hdr_walk.py` 打开真实样片，AX 定位并点击高光滑杆/开关/复位、HDR/SDR 切换，12/13 PASS（唯一 FAIL 为 osascript 置前台 TCC 权限，不影响 AX 点击）。剩余真实缺口见文末。

## 1. 读取与版本

- [x] 1.1 主图探测与能力判定：`HdrDetection::select`（PQ→ISO→Apple 优先级、分支声明、`SdrBase`、`reason`），Apple 桥接用 `kCGImageAuxiliaryDataTypeHDRGainMap/ISOGainMap` + 主项色彩空间名。真机样片探为 Apple 增益图（基底 P3）；高位深 SDR 沿用 SDR。声明冲突/损坏沿用既有 `ColorLabel` 分流。
- [x] 1.2 PQ HEIC 浮点解码：`kCIImageExpandToHDR` → `kCIFormatRGBAf` + 扩展线性 sRGB → 32-bit 浮点读回。真机核对黑位/中间调/参考白/超白阶梯：max≈3.49、min≈−0.026、约 150 万超白样本、无 NaN；方向单一应用一次，无重复转换。
- [x] 1.3 增益图展开与 SDR 基底：Apple 增益图经系统展开路径读出；ISO 分支按容器开放（本机无 ISO 样片，选择逻辑以夹具核对）；`sdr_base` 随分支冻结，失联保留版本与解释并标受阻。
- [x] 1.4 持久初始 HDR 版本：`EditDocument.hdr`（schema v23/engine 0.25.0）随文档保存；`baseline_for_hdr` 首次打开即绑定解释；`hdr_interpretation_suffix` 进底图缓存键与冻结修订；archive v23 白名单；JSON 往返、版本派生、显影键隔离取证。初始写入失败与重连沿用既有存档保护路径（未新增专项故障注入）。

## 2. 编辑与显示

- [x] 2.1 HDR 高光与入口：`HdrHighlightOps`（`Y′=1+x·2^(EV·x/(x+0.25))`，EV∈[−2,2]，Y≤1 直通、RGB×Y′/Y、alpha 直通）与 `PlanStep::HdrHighlight`（曝光+白平衡后、基础光色前）接共享管线；像素夹具核对白点连续、超白单调、中间调旁路、通道比例与 alpha、步骤位置、生效进身份/停用不进。归档后补齐编辑入口全链：`EditPatch::Hdr`（冻结解释从已确认段继承，非 HDR 源拒绝、越界 EV 不落地）+ `hdr_panel.js`／`hdr_controls.js` 滑杆/开关/复位 + 生产页接线；真机 GUI 走查 AX 定位并点击高光滑杆/开关/复位成功（见 `gui/gui.json`）。
- [x] 2.2 扩展值算子语义：回归测试证明超白与负通道经明度/RGB 曲线、光色点算子后保留（有界端点偏移 + 有符号扩展既有语义，无需改截断点）；LUT 越界旁路、分色/分级/黑白差值回写沿用既有实现。当前工具组合都能保留扩展值，故无「不兼容组合」需阻断；旧 SDR 逐字节不变。
- [x] 2.3 共用目标亮度/色域/输出白：核心 `shoulder(K,H)` 供 SDR(0.75/1)、PQ(H=1000/203)、EDR(headroom) 三用，`pq_shoulder`/`edr_shoulder`/`gamut_map`（同亮度中性收敛）数值夹具核对单调/连续/有界；`to_sdr8_from_hdr` 压入超白并消除负通道，普通 SDR 走 `to_srgb8` 逐字节不变。白底/白水印以参考白 1.0 在映射后目标线性空间合成（复用 `FrozenOutput::finish` 的线性白语义，R3）。
- [x] 2.4 高精度帧与原生 EDR 呈现：io 层交付 `HdrFloatOutput`/`decode_hdr_float`；`edr_view_bridge.m` 建立 `CAMetalLayer` + `RGBA16Float` 承载 NSView，`wantsExtendedDynamicRangeContent` 开启、EDRMetadata 留空；Rust `EdrView` 句柄（headroom、创建/附着/放置/隐藏/上传 half 帧），Tauri 命令 `prod_edr_*` 附着到主窗口、按视口放置并上传浮点帧。真机探针确认 potential headroom=16.0、Metal 设备可用、RGBA16Float+EDR 开关有效。NSView 需主线程，GUI 走查的 `edr_view` 测试按环境忽略。
- [x] 2.5 HDR/SDR 切换、对照、屏幕变化与旧帧拒收：前端 `hdr_view.js` 状态机（sdr/hdr/simulated 三态、headroom>1 且 EDR 可用才原生、换屏推进代次、序号+代次+模式三重旧帧拒收、模式与编辑身份分离）7 项测试；`edr_controller.js` 把状态机接到 `prod_edr_*` 命令（进入 HDR 才附着、切 SDR/模拟撤下、上传失败降级），6 项测试。归档后补齐：生产页实例化状态机与控制器，光色面板加 HDR/SDR 查看条（仅 HDR 版本显示），能力探测与视口同步；真机 GUI 走查按钮 AX 可达且点击成功（当前 EDR 不可用显示「SDR 模拟」标注）。原生层失效/恢复的实屏动态观察未做（无真实 EDR 呈现设备闭环）。

## 3. 出片与交付

- [x] 3.1 HEIF10 试写与目标标记：`writeHEIF10Representation` + `kCGColorSpaceITUR_2100_PQ`；真机试写 depth=10、profile=Rec. ITU-R BT.2100 PQ、阶梯 `[0,0.1,0.2,0.5,1,1.5,2,4]` 回读 `[0,0.1,0.2,0.49,1.02,1.52,2,4]`（8 级可区分、无重复传递函数）；`can_encode_heif10` 小样往返能力门；`encode_hdr` 从工作图编码路径取证。
- [x] 3.2 接入面板与预检：`EncodeFormat::Heif10`/`OutputFormat::Heif10` 进能力表（第 7 项）、`is_hdr` 标记、扩展名 `.heic`、Tauri 能力表带 `hdr` 字段；`write_hdr_export` 在导出执行侧走浮点编码；预检对 HDR 目标强制单张 scope、要求版本带有效未受阻 HDR 段、平台能力门；混合组图中 HDR 行受阻而 SDR 行可提交。100% 局部与读回裁片的逐项取样对照未逐项 GUI 走查。
- [x] 3.3 持久化与恢复：HDR 解释入档并进冻结修订（1.4）；格式串随 `extension()` 进队列冻结串，续跑按原规格；发布前核验/暂存清理沿用 V3-18 `Staged` 事务路径。归档后补齐：单张 `submit_export` 接纳点校验 HDR 目标必须来自有效未受阻 HDR 段 + 平台能力（SDR 源冒充有专项测试）；真机故障注入三项——受限编码预算拒绝且不留成片、写盘故障不留成片且同规格重试成功、取消后租约/忙状态归还且无成片（见 `tests/v319_hdr_entry_walkthrough.rs`）。
- [x] 3.4 交付与归档：全量 `./scripts/check.sh` 绿；能力规范增量合入 `single-photo-hdr`（新建）、`sdr-color-display`、`resumable-export-queue`，索引更新。归档后补齐服务层真机端到端（打开真实 HEIC→绑定解释→高光补丁→导出 PQ HEIC→独立回读 PQ 声明与尺寸）与正常入口 GUI AX 走查（控件可见/可点/切换，`gui/gui.json`）；提交按内聚能力块重组为 4 块并有归档后补齐提交。

## 归档后补完与复测

- 工作区和成片预览从同一浮点成像结果交付预算内的原生帧。WebView 按已接纳的帧键提交呈现，原生端验证当前窗口的实时 headroom。选片、对照、弹层和能力变化时撤下或更新原生层，能力不足时保留标注过的 SDR 模拟。
- HDR HEIC 选项已从正式修图导出面板走通。以真实 Apple 增益图 HEIC 生成成片，独立读取到 4032×3024、10 位、Rec. ITU-R BT.2100 PQ。以 ISO 增益图阶梯核对 HDR 转 SDR 的 100% 局部与 PNG 裁片逐像素一致，超白压入后仍可分辨。SDR 与 PQ 先映射照片，再合成成片白底和文字。当前单张 HDR 队列冻结确认文档，重开后无需加载原工作区即可用原规格继续，通过 10 位成片回读。
- 用 Core Image 生成带真实 ISO 辅助项的 JPEG 和 HEIC 阶梯夹具。两种容器均经正式读取入口识别 ISO 并展开超白，四级亮度独立读回。可复现输入见 `fixtures/v3-19/`，生成脚本见 `fixtures/tools/gen_v319_iso_gainmap.swift`。Apple 增益图真实照片也已复测。
- 初次打开 HDR 时排队保存输入解释。同源 SDR 基底和 HDR 原片可从「对照与版本」另建方案，各请求按文档所选解释解码。桌面从菜单新建 SDR 基底方案通过，同源 HDR／SDR 相互切换由服务测试覆盖。旧 SDR 的输出规则及已冻结任务各自按已有规则求值。

生产桥接的独立窗口测试成功提交 `RGBA16Float` drawable。该环境只报告一块屏幕，潜在 headroom 为 16，实时值为 1。正式桌面因此呈现「SDR 模拟」。真实 EDR 亮度和物理换屏仍缺实屏观察。ISO 测试输入为可复现的编码文件，现有相机原片证据来自 Apple 增益图。多人或 RAW 与 HDR 的组合未单独走查。
