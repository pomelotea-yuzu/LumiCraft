# UI08 中途交接 · 适窗网格伪影（2026-12-05）

> 交接人：小沃（WorkBuddy）。接手人请先读本文件，再读
> [implementation-log.md](implementation-log.md) 与 [design.md](../design.md)。
> UI01 的 T01–T07 已完成并提交，本文件只覆盖 T08 卡住的最后一个问题。

## 1 · 交接时的整体状态

- 已提交本地两个 commit：`4558b7e`（T01–T07 全量）、`91fa565`（T08 首批修复）。
- 门禁全绿：Node 60 条 + fmt/clippy/cargo test + 洁净度。
- 已完成并验证（真 GUI，AX + CGEvent 真指针）：
  - 空白态启动、打开面板取消、开图失败反馈、旧档接续（r5→r13）；
  - 工具页签切换、返回调整恢复、裁剪/渐变真指针拖拽与松手结算（r7/r8/r11）；
  - 撤销/重做与快照往返、窄窗 960×640、导出对话框开/关。
- T08 剩余：网格伪影定位（本文件主题）→ 导出真 PNG → 关进程重开核对 → T09 归档。
- 遗留确认项：混色数值提交的实机验证（右栏「颜色混合」折叠组自动化无法展开，
  AXPress/AXConfirm/坐标点击/合成滚轮/AXScrollToVisible 全部试过无效；需人工展开填值，
  或继续研究 AX 路径）。其余 UI01-01/02/04 场景自动化已覆盖。

## 2 · 卡住的问题（唯一未定位项）

**现象**：clarity（清晰度）≠ 0 时，**fit（适窗）视图**整幅照片叠加规则方格网；
clarity = 0 时同视图干净。裁剪工具视图（同为 fit 渲染 + 棋盘格示意）被用户描述为
「泛白的格子」。100%（1:1）视图 clarity ≠ 0 时**无**网格。

**频谱证据**（窗口截图 → BMP → 残差自相关，脚本见
[artifacts/ui01-verification/analyze_grid_spectrum.py](../artifacts/ui01-verification/analyze_grid_spectrum.py)）：

| 帧 | 残差 rms（列/行） | 最强周期 |
|---|---|---|
| r84 clarity=0, fit | 5.07 / 6.71 | 无（杂乱负相关） |
| r85 clarity=0.4, fit | **13.82 / 17.08** | **7 物理像素，corr 0.86/0.83，谐波 14/21** |
| r85 clarity=0.4, 100% | 干净 | 无 |

截图全分辨率存档：`/tmp/ui01-r84.png`（无网格）、`/tmp/ui01-cl40-fit.png`（网格）、
`/tmp/ui01-cl40-100b.png`（100% 干净）——**/tmp 会丢，接手后先复制到
`artifacts/ui01-verification/`**。分析时注意：截图物理像素与 fit 帧像素是否 1:1
取决于屏幕缩放（本机窗口 1280 逻辑宽截图 2652 物理，dpr 约为 2.07，含阴影边；
**未最终核实**），周期 7 的物理/帧换算没钉死。

## 3 · 已排除（都做过实验，别重跑）

1. **clarity 邻域算法本身**：2px 棋盘 pattern 与白噪声输入的响应 ratio ≈ 1.00
   （`neighborhood.rs` 测试 `clarity_checker_pattern_response`、`clarity_noise_band_response`，
   带 `--nocapture` 看数字）。
2. **fit_rotated 的面积平均数学**：spans/weights 教科书正确（权重和=1，有测试）；
   带聚合、quarter_turn 单点取样对整数网格映射一一对应。
3. **纯 Rust 全链路复现失败**：`exec.rs` 的 ignored 测试
   `diag_fit_periodicity_with_quarter_turn_and_crop`（`cargo test -p lumicraft-core
   diag_fit -- --ignored --nocapture`）用**完全相同**的构图参数
   （5568×3712、quarter_turns=1、crop(643,1998,2592×1944)、fit→1697×1273、
   clarity 0.4、确定性噪声源）跑 `fit_rotated`：列均值残差**无任何周期**
   （corr |<0.14|）。
4. **手势/队列/前端帧处理**：fit 与 100% 走同一 canvas 显示链路；网格在帧数据里
   （100% 同链路干净）。patch_queue 与本次无关。
5. **交互语义 bug 已修掉一批**（不是本问题但同会话暴露）：setView 同值短路、
   换图残留工具态、预览 15s 超时自救——都在 `91fa565`。

## 4 · 剩余疑点（按嫌疑排序，这是接手后的工作清单）

1. **真实显影输入 vs 合成噪声**（最可疑）。真实链路喂给 fit_rotated 的
   `input` 是 **CIRAWFilter 显影输出**，不是我的合成噪声。若显影输出本身带
   周期性 pattern（demosaic 残留、行噪声），clarity 的 fine(2px)−coarse(12px)
   带通可能在**真实数据**上放大它，而合成噪声测不出。→ **建议第一步**：离线把
   显影中间产物导出成 fixture（服务层加临时 dump，或用 `LUMICRAFT_AUTOOPEN` +
   前端帧转储），把**真实源数据**喂进 diag 测试复现。
2. **plan 链路的完整 stage**。真实预览走 `execute_plan`/`execute_full_band_with`
   （含 PointOps/curves/mix 的 SampleStage），我的测试只传了 `SampleStage::NONE`
   + detail。r85 的档案含曝光/色温/亮度/自然饱和度 25/曲线(端点 2900)/渐变——
   应把完整 snapshot 喂进去复现（`RenderPlan::compile(&ImagingSnapshot, target)`）。
3. **前端 fit 请求参数与帧尺寸没核实**。日志显示 fit 帧=1910×1273，但按成片
   2592×1944 fit 进 1910×1273 画布推算应为 1697×1273——**1910 说明 fit_extent
   用的是 G 全图尺寸或 previewTarget 的 grid 有别的语义**，与设计（fit 视图=
   成片 O 适窗）可能不一致。先在 `prod_preview`/`previewTarget` 两侧打印请求
   与 out 尺寸，弄清 fit 帧里图像区域的实际矩形（顺带解释黑边）。
4. **max_pixels 预算与分带**。fit_band_rows 按预算算带高（ow=1910 → 约 65 行/带），
   真实请求的 max_pixels 若不同，分带不同；`take_window_detail` 的邻域窗口在
   **带 footprint 边界**截断（每带 65 行、halo 12），测试同码未复现，但真实
   max_pixels/带高组合可能触发。打印真实请求的 max_pixels 与 band 高度。

**定位策略提醒**：网格周期 7 太具体，一旦哪个环节复现出 7 或其倍数周期，
从那里往下查就是了。反过来，任何「合成数据复现失败」的实验不要再做变体——
缺的一定是真实数据或真实参数。

## 5 · 环境与命令（接手即用）

- 构建：`cd apps/desktop && npm run build:release`（**前端打进二进制**，改完必须重建）。
- 启动：`LUMICRAFT_AUTOOPEN=<原片绝对路径> ./target/release/lumicraft-desktop-proto`
  （后台任务方式跑，shell 子进程会被回收）。开图走与面板相同的 `prod_open`。
- AX 驱动：`~/Developer/tools/uiauto/axlib.py`。要点：
  - `app_pids('lumicraft-desktop-proto')` 返回多个 pid，用 `ax.windows(p)` 过滤；
  - **AXPress 对按钮可靠，但 WKWebView 里 `<details>/<summary>` 的展开点不动**
    （混色折叠组打不开的原因），AXIncrement 对 HTML slider 有效；
  - CGEvent 真指针拖画布/滑杆有效（先 AXRaise + sleep，指针事件偶发到不了窗口，
    重试一次即可）；
  - 截图：`screencapture -x -l <windowid>`（windowid 用 CGWindowList 按 owner 过滤，
    脚本见 git 历史 2026-12-05 会话或重写，10 行 ctypes）；窗口被抢前台时先 Raise。
- 门禁：`./scripts/check.sh`。诊断测试跑法：
  `cargo test -p lumicraft-core diag_fit -- --ignored --nocapture`。
- 常量：fit 帧日志在 `artifacts/tauri-editing-pipeline/logs/production.jsonl`
  （`ipc` 行有请求参数与帧尺寸）。存档库：
  `~/Library/Application Support/app.lumicraft.prototype/workspace/lumicraft.edits.sqlite3`
  （photo_id 10 = T12_landscape_retry.NEF，r85 含 clarity 0.4）。

## 6 · 已经交付的修复（91fa565，别重复做）

- `setView` 同值点击也重新取帧；裁剪工具下禁用适窗/100%。
- 换图重置工具态回「调整」（修「换图画面没跳转」的观感）。
- `requestPreview` 15s 超时自救（IPC 断链显式报错并可自愈）。
- panel.js 圆盘入组、patch_queue 重写、导出对话框、dev 隔离——见 implementation-log。

## 7 · 给接手人的直接建议

1. 先把 `/tmp` 三张截图抢救进 `artifacts/ui01-verification/`。
2. 按 §4 顺序做实验；每做完一个在 §3 或 §4 标注结论，别让下一个实验重复。
3. 伪影修复属于 C05 能力域（B11/B12 未测项被 UI01 真机验收暴露），**用户已明确
   同意在 UI01 change 内修复、不新开 change**；修完把增量规范并入
   `openspec/specs/basic-adjustments/spec.md` 时注明 B11/B12 补测。
4. 用户验收口径：修复后 5568×3712 真照片 fit 视图 clarity ±40 不得有可见规则网格；
   修不清就如实写 untested，不得放宽判据冒充通过（AGENTS.md 红线）。
