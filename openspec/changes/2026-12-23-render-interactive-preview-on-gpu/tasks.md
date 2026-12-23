# V4-5.5 · 实施任务

所有任务在同一个 Change 内交付。顺序按实现依赖组织。验收用[设计中的测量方法](design.md#验收测量)和[能力规范](specs/photo-editing-workspace/spec.md)。

## 1. 基线和可行性

- [x] 1.1 保存 V4-05 对照包和样本身份，按实际可用输入、效果、倍率、窗口和最大受支持的工作负载建立覆盖表。包含目前真实可复现的慢组合，单列能由正式入口打开的尺寸、工作集和设备纹理边界实例。记录各算子实际进入的执行入口和回退条件。
  - 实际结果：对照包与身份写 `artifacts/v4-5.5-verification/baseline/identity.json`（V4-05 候选 `d915ead9` DMG SHA-256 `fd459036…10b`、应用二进制 `8c4f3580…518`，与 `installed-gpu/LumiCraft.app` 一致；HEAD `fbd523b0` 仅文档改动）。机器 Apple M5 Pro/24 GB、macOS 27.2.1、3024×1964 内建 120 Hz 屏、默认窗 1280×800 点 @2x（V4-05 section4 视口 1820×1084，适窗输出 1626×1084；AUTOOPEN 布局适窗 1820×1214）；Metal 最大 2D 纹理 32768、maxBufferLength 14.3 GB。覆盖表见 `artifacts/v4-5.5-verification/coverage.md`：输入家族（JPEG/PNG/TIFF16/HEIC/WebP/AVIF/RAW NEF·DNG·CR3·RAF·ARW/HDR ISO 增益图；WebP、AVIF 与真实 PQ/Apple 增益图无样片记缺口）；全部计划步骤逐项记录了 CPU 正式入口、现仅有的三处 GPU/加速入口（`PointwiseGpu` 适窗链、`lens_metal` 镜头虚化、`try_raw_fit_fast`/`try_fit_exposure_fast` 缩放显影/曝光）与回退条件（非手势/非 Fit·Region·Scaled/非 HDR/白名单与 `pointwise_chain` 表达范围/≥30 万像素门槛/预算与缓存/`needs_full_frame_postprocess` 等）；窗口、倍率（适窗/100%/自定 1.5×/构图/对照/修边）与最大工作负载（Work 1.1 GB，单图 68.75 MP、普通图冷开 45.83 MP）。边界实例用正式入口 `LUMICRAFT_AUTOOPEN` 实测（`scripts/v455_boundary_open.py`、`baseline/boundary-open.json`、合成图 `fixtures/syn-*.png`）：可打开 20.7 MP NEF/JPEG、12–30 MP DNG/HEIC/TIFF/CR3/RAF、42.2 MP ARW、60.2 MP ARW（缩放显影 53.3 ms）、42.25 MP PNG（6500²）；被拒 49 MP PNG（`service.budget.work`，峰值 1.176 GB）、67.1 MP（`service.budget.work`，含 16384×4096 纹理边界宽幅）、70 MP（`service.budget.over_limit.work`）、44.8 MP CR3（`io.decode.raw_decode_failed`）。慢组合复现：V4-05 `section4-gpu` RAW L1 适窗/100%/自定 `renderUs` 中位 20.3/22.8/27.9 ms（仍 >16.67 ms），另以 `crates/lumicraft-service/examples/v455_pipeline_probe.rs` 在正式 `EditorService` 上测 NEF/JPG 的 L0/L2(+曲线)/L3(+局部渐变)：L2 适窗手势 29.3/10.3 ms、100% 手势 348.8/443.3 ms、L3 适窗手势 417.9/672.3 ms，正式帧在曲线/局部下退化为完整工作图（213–391 ms）——当前无组合达 60 fps，退化触发点为曲线使 `PointwiseChain` 失效、局部使 Fit 白名单失效、改显影参数使区域/小图缓存失效。记录 `baseline/pipeline-probe.jsonl`。
- [x] 1.2 扩展正式输入和显示探针。分别记录驱动、正式事件及应用接纳，对齐各阶段耗时与照片实际呈现。用当前屏幕的有效刷新序列和照片区域校准测试，对已知漏帧、重复内容、局部与 HDR 高光变化、诊断开关和采样时钟做对照。
  - 实际结果：扩展 `scripts/probes/sck_display_probe.swift`（按 region 所在显示器/`--display` 选屏；物理像素 2x 输出；`displayTime`、`startWallNs`、`displayWallNs`、回调 `wallNs`；8×8 图块哈希与 `changedMask`；`--hdr` 用 SCK HDR 预设 xf44 PQ 10bit 4:4:4，PQ EOTF 得 `peak`/`hiCount`；`maxRefreshHz`/`pointPixelScale`），新增 `scripts/probes/v455_display_pattern.swift` 已知节拍图案窗口（小补丁/HDR 高光/故意冻结）与 `v455_display_calibration.py`：SDR 下 local 15/15×2、冻结段 0 变化、HDR 段仅 1/15 不可分辨；HDR 捕获下 local 15/15×2、HDR 段 15/15、峰值 1.21/2.49、冻结段 0；刷新槽中位 8.33 ms、p95 16.67 ms（8.33×393 + 16.67×45）；更新→displayTime 中位 +12.9 ms/p95 +16.6 ms（`probes/display-calibration.json`）。正式应用新增跨进程墙钟诊断：`prod_clock_anchor`（JS invoke 前后记 `performance.now`，写 fix02 `clock` 行）、fix02 每行接收 `wallNs`、c12-preview 每帧响应 `wallNs`、诊断开启时 0.8 s 记录 `prod_gui_geometry`（窗口内容区/画布 CSS 矩形）。`v455_input_display_probe.py` 在候选包 `builds/20261223-203008-f7cd825b` 上以真实 CGEvent 拖动曝光并只采画布区域（1820×1216 物理像素）：off/c12/diag/all 四组均为 targets 26、enqueued 27、accepted 27、rejected 0、draws 30、SCK 变化 28（27 个对应 draw）；阶段中位 ms：driver→target 1.35–1.55（p95 2.98–4.23）、target→enqueued 0、enqueued→accepted 1、accepted→sent 3、sent→draw 26（p95 28–30）、draw→displayTime 15.6–17.0（p95 19.6–20.3）、首驱动→首上屏 60.6–80.4、末候选 draw→上屏 12.3–20.0；c12 组 sent→Rust 响应 21.7（render 21.47、encode 0.17）；墙钟锚点偏移差 0.3–0.8 ms（RTT≤2 ms）。诊断开关各阶段差 ≤1.4 ms（噪声内）。结果 `probes/input-display.json` 与 `1.2-summary.md`。边界：滑杆 target 行未带 `event.timeStamp`；输入后第一帧为 `begin` 前未记 target（26/30）。
- [x] 1.3 以同一 RAW 分辨显影到位图与显影到 Metal 纹理的耗时和画质，跑大 RAW 的最重可叠加组合，验证 100% 下改变上游曝光、改变重算子参数和去往未缓存区域。将未达预算的主要阶段带入下面相应任务。
  - 实际结果：新增 `scripts/probes/v455_raw_metal_probe.swift`（结果 `probes/raw-metal-*.json`）：同一 CIRAWFilter+`CIContext` 下 `render(toBitmap:)` 与 `render(to: MTLTexture rgba32Float)` 逐样本对照——纹理输出相对位图上下翻转（flipY 后最大/平均差 **0**，8267 万样本含超白/alpha 全等）；整幅热渲染 NEF 20.7MP 101→98 ms、CR3 30MP 100→87 ms、ARW 60MP 277→238 ms，缩放 29→29 ms / 83→77 ms；纹理路径省去同步回读（75–205 ms），CI 与后续 Metal 计算同一命令缓冲顺序提交同量级（98/77/244 ms）；改 EV 复用滤镜 NEF 整幅 4.8 ms、CR3 5.1 ms、缩放 0.9–1.0 ms，**ARW 60MP 整幅仍 ~206 ms**。扩展 `examples/v455_pipeline_probe.rs`（L4 加降噪/锐化/清晰度/纹理/去雾，`detail.sharpen` 手势与 100% 远角目标；`probes/pipeline-probe-l4.jsonl`、`probes/pipeline-probe-arw60-l4.jsonl`）：NEF/JPG L4 适窗手势 10.8/8.8 s、100% 手势 1.16/1.18 s（远角 916/1040 ms，改 sharpen 995/881 ms）、1.5× 1.32/1.45 s，正式帧同参数缓存仅 14–19 ms；NEF L2 100% 手势 343 ms、L3 适窗 418 ms（曲线/局部使候选回退）；ARW 60MP L0 fit 手势 47 ms、L2 fit 111 ms/100% 572 ms（1 帧 `service.budget.work`）、L3 fit 1000 ms，**L4 全部目标被 `service.budget.work` 拒绝**。主要未达预算阶段：60MP 整幅显影/改 EV ~206 ms；重邻域算子 CPU 0.9–10.8 s 且远角无复用；曲线/局部整链回退；60MP L4 预算拒绝——已带入 2.1–2.4（`1.3-summary.md`）。
- [ ] 1.4 从正式修图页验证原生照片层位于透明网页照片区域下方，网页覆盖和模态正确合成，输入仍由现有工具接收。用真实呈现帧试通按需取色，核对坐标、色域与迟到结果。

## 2. 成像链和资源

- [ ] 2.1 接入常驻普通图与 Core Image 到 Metal 纹理的 RAW 输出。维持解码器核验、方向、显影参数、坐标和有效位深。复用相同设备和资源，分辨可缓存阶段与必须重算的设置，核对位图与纹理的浮点和显示结果。
- [ ] 2.2 按同一渲染计划执行全部既有效果。复用现有 Metal 点算子和镜头模糊，扩展曲线、混色、LUT、创意效果、蒙版/局部、修复、构图/形变、人像、邻域滤镜、景深/动态模糊、图层和 HDR。对照覆盖表逐项记录 GPU 或 CPU 路径，验证实际组合中没有因单个效果而撤销整条基础链的加速。
- [ ] 2.3 按算子足迹和版本化依赖实现视口、取样边界、邻域、受影响区和中间结果复用。覆盖多级滤镜、修复的跨区读入、图层、RAW 完整显影后处理及边角接缝。与同配方完整求值比对 100%、适窗、任意倍率及不同画布尺寸。
- [ ] 2.4 为常驻纹理、缓存、过渡资源和有限在途帧收账。验证预算不足、缓存失效、后台导出争用、GPU 失败和关闭窗口后能收敛并恢复。记录回退的实际性能，修复正常负载中的回退导致的掉帧。

## 3. 正式画布与状态

- [ ] 3.1 接入 SDR、P3 和原生 EDR 主画布，完成显示转换、纹理直达呈现以及直方图小结果交付。跟随取景、裁框、布局、缩放、屏幕及 headroom，走查光标取样、覆盖、画笔、快捷键焦点、模态面板、对照和版本切换。
- [ ] 3.2 使默认手势输入独立于渲染回执推进。盘点只在松手提交的连续控件，接通正式草稿、取消和一次确认。走查曝光、肤质、形变及重效果自身的正常操作，验证初次拖动、再拖和渲染迟到都能继续接受输入。
- [ ] 3.3 接通非阻塞呈现和连续取景接纳。用输入快于渲染、反向和平移过缓存边界验证可见帧递增、在途与待办有界、末值正确。验证撤销、取消、确认、切片或换显示环境时，已经提交的旧 drawable、统计和取色结果仍不能覆盖当前状态。
- [ ] 3.4 对照 CPU 参考、GPU 预览、确认帧和导出回读，验证亚像素取样、边缘、局部绑定、RAW 高光、人像、图层、HDR 和透明边缘。走查松手即换片或导出、重开及末值、撤销重做，核对已保存和冻结修订。

## 4. 实测并交付

- [ ] 4.1 构建正式候选安装包，在默认设置从修图入口做覆盖表的单项对照及多效果叠加验收。实际呈现逐秒至少 60 个有效照片新帧，核对运行中的后台出片和长时间连续操作。记录输入到照片呈现及松手补清延迟，核对每类路径的画质与资源。
- [ ] 4.2 逐个复现、定位和修复未达标的受支持样本或组合。在相同场景复测改动，并在整合候选包回归相邻算子、视图和资源恢复。若有效输入、合成或呈现取证不足，补齐取证再判断。
- [ ] 4.3 整个 Change 收尾统一执行一次 `./scripts/check.sh`。证据写入 `artifacts/v4-5.5-verification/`，用实际候选版记录验证范围、最差一轮和失败处理。在规范与任务均通过后，合入规范增量、归档并更新索引。
