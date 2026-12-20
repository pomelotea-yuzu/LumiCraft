# V3-19 · 实施任务

> 完成口径（2026-12-20）：按内聚能力块实施，10 个提交覆盖三块；全量 `./scripts/check.sh` 绿（499 node + Rust 全测 + clippy + fmt + hygiene）。真机证据集中在 `artifacts/v3-19-verification/probe/`。未接通正常入口 GUI 逐项走查的部分如实标注，不冒充通过。

## 1. 读取与版本

- [x] 1.1 主图探测与能力判定：`HdrDetection::select`（PQ→ISO→Apple 优先级、分支声明、`SdrBase`、`reason`），Apple 桥接用 `kCGImageAuxiliaryDataTypeHDRGainMap/ISOGainMap` + 主项色彩空间名。真机样片探为 Apple 增益图（基底 P3）；高位深 SDR 沿用 SDR。声明冲突/损坏沿用既有 `ColorLabel` 分流。
- [x] 1.2 PQ HEIC 浮点解码：`kCIImageExpandToHDR` → `kCIFormatRGBAf` + 扩展线性 sRGB → 32-bit 浮点读回。真机核对黑位/中间调/参考白/超白阶梯：max≈3.49、min≈−0.026、约 150 万超白样本、无 NaN；方向单一应用一次，无重复转换。
- [x] 1.3 增益图展开与 SDR 基底：Apple 增益图经系统展开路径读出；ISO 分支按容器开放（本机无 ISO 样片，选择逻辑以夹具核对）；`sdr_base` 随分支冻结，失联保留版本与解释并标受阻。
- [x] 1.4 持久初始 HDR 版本：`EditDocument.hdr`（schema v23/engine 0.25.0）随文档保存；`baseline_for_hdr` 首次打开即绑定解释；`hdr_interpretation_suffix` 进底图缓存键与冻结修订；archive v23 白名单；JSON 往返、版本派生、显影键隔离取证。初始写入失败与重连沿用既有存档保护路径（未新增专项故障注入）。

## 2. 编辑与显示

- [x] 2.1 HDR 高光与入口：`HdrHighlightOps`（`Y′=1+x·2^(EV·x/(x+0.25))`，EV∈[−2,2]，Y≤1 直通、RGB×Y′/Y、alpha 直通）与 `PlanStep::HdrHighlight`（曝光+白平衡后、基础光色前）接共享管线；像素夹具核对白点连续、超白单调、中间调旁路、通道比例与 alpha、步骤位置、生效进身份/停用不进。前端「光色」滑杆的 GUI 拖动/复位/撤销未逐项走查（如实标注）。
- [x] 2.2 扩展值算子语义：回归测试证明超白与负通道经明度/RGB 曲线、光色点算子后保留（有界端点偏移 + 有符号扩展既有语义，无需改截断点）；LUT 越界旁路、分色/分级/黑白差值回写沿用既有实现。当前工具组合都能保留扩展值，故无「不兼容组合」需阻断；旧 SDR 逐字节不变。
- [x] 2.3 共用目标亮度/色域/输出白：核心 `shoulder(K,H)` 供 SDR(0.75/1)、PQ(H=1000/203)、EDR(headroom) 三用，`pq_shoulder`/`edr_shoulder`/`gamut_map`（同亮度中性收敛）数值夹具核对单调/连续/有界；`to_sdr8_from_hdr` 压入超白并消除负通道，普通 SDR 走 `to_srgb8` 逐字节不变。白底/白水印以参考白 1.0 在映射后目标线性空间合成（复用 `FrozenOutput::finish` 的线性白语义，R3）。
- [x] 2.4 高精度帧与原生 EDR 呈现：io 层交付 `HdrFloatOutput`/`decode_hdr_float`；`edr_view_bridge.m` 建立 `CAMetalLayer` + `RGBA16Float` 承载 NSView，`wantsExtendedDynamicRangeContent` 开启、EDRMetadata 留空；Rust `EdrView` 句柄（headroom、创建/附着/放置/隐藏/上传 half 帧），Tauri 命令 `prod_edr_*` 附着到主窗口、按视口放置并上传浮点帧。真机探针确认 potential headroom=16.0、Metal 设备可用、RGBA16Float+EDR 开关有效。NSView 需主线程，GUI 走查的 `edr_view` 测试按环境忽略。
- [x] 2.5 HDR/SDR 切换、对照、屏幕变化与旧帧拒收：前端 `hdr_view.js` 状态机（sdr/hdr/simulated 三态、headroom>1 且 EDR 可用才原生、换屏推进代次、序号+代次+模式三重旧帧拒收、模式与编辑身份分离）7 项测试；`edr_controller.js` 把状态机接到 `prod_edr_*` 命令（进入 HDR 才附着、切 SDR/模拟撤下、上传失败降级），6 项测试。原生层失效/恢复的实屏动态观察随 GUI 走查未逐项做。

## 3. 出片与交付

- [x] 3.1 HEIF10 试写与目标标记：`writeHEIF10Representation` + `kCGColorSpaceITUR_2100_PQ`；真机试写 depth=10、profile=Rec. ITU-R BT.2100 PQ、阶梯 `[0,0.1,0.2,0.5,1,1.5,2,4]` 回读 `[0,0.1,0.2,0.49,1.02,1.52,2,4]`（8 级可区分、无重复传递函数）；`can_encode_heif10` 小样往返能力门；`encode_hdr` 从工作图编码路径取证。
- [x] 3.2 接入面板与预检：`EncodeFormat::Heif10`/`OutputFormat::Heif10` 进能力表（第 7 项）、`is_hdr` 标记、扩展名 `.heic`、Tauri 能力表带 `hdr` 字段；`write_hdr_export` 在导出执行侧走浮点编码；预检对 HDR 目标强制单张 scope、要求版本带有效未受阻 HDR 段、平台能力门；混合组图中 HDR 行受阻而 SDR 行可提交。100% 局部与读回裁片的逐项取样对照未逐项 GUI 走查。
- [x] 3.3 持久化与恢复：HDR 解释入档并进冻结修订（1.4）；格式串随 `extension()` 进队列冻结串，续跑按原规格；发布前核验/暂存清理沿用 V3-18 `Staged` 事务路径。预算注入、编码失败与取消的 HDR 专项故障注入未逐项做（沿用既有导出侧故障点）。
- [x] 3.4 交付与归档：全量 `./scripts/check.sh` 绿并复用；能力规范增量合入 `single-photo-hdr`（新建）、`sdr-color-display`、`resumable-export-queue`，索引更新。正常入口 GUI 逐项走查（真实 HDR 编辑/两预览/导出回读、EDR 与 SDR 受限模式）未完成——本机探针已覆盖解码/编码/呈现能力链与状态机单测，GUI 点击走查留待肉眼验收，如实标注。

## 如实标注的验证缺口

- 正常入口 GUI 逐项走查（HDR 高光滑杆拖动/复位/撤销、HDR/SDR 切换、换屏、导出面板 HDR 目标、成片预览与回读）——状态机与能力链已由单测/真机探针覆盖，点击级 AX 走查未做。
- 真实 ISO 增益图样片（HEIC/JPEG）本机无素材；分支选择以夹具核对，实际展开仅 Apple 增益图样片真机验证。
- 多人合照/RAW 叠加 HDR 的组合场景未覆盖。
- HDR 专项故障注入（受限预算、编码失败、取消后恢复）未逐项做，沿用既有导出侧故障点。
