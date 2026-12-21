# UI08 中途交接 · 适窗网格伪影（2026-12-05）

> 交接人：小沃（WorkBuddy）。接手人请先读本文件，再读
> [implementation-log.md](implementation-log.md) 与 [design.md](../design.md)。
> UI01 的 T01–T07 已完成并提交，本文件只覆盖 T08 卡住的最后一个问题。

> **2026-12-05 更新**：本问题**已定位并修复**，见 [§8](#8--2026-12-05-结论已定位并修复)。
> §3/§4 每条都补了结论，别再重跑。截图已抢救进
> `artifacts/ui01-verification/`，归因脚本 `verify_alpha_grid_hypothesis.py` 可复现。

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

## 2 · 卡住的问题（已定位，见 §8）

**现象**：clarity（清晰度）≠ 0 时，**fit（适窗）视图**整幅照片叠加规则方格网；
clarity = 0 时同视图干净。裁剪工具视图（同为 fit 渲染 + 棋盘格示意）被用户描述为
「泛白的格子」。100%（1:1）视图 clarity ≠ 0 时**无**网格。

**频谱证据**（窗口截图 → BMP → 残差自相关，脚本见
[artifacts/ui01-verification/analyze_grid_spectrum.py](../../../../../artifacts/ui01-verification/analyze_grid_spectrum.py)）：

| 帧 | 残差 rms（列/行） | 最强周期 |
|---|---|---|
| r84 clarity=0, fit | 5.07 / 6.71 | 无（杂乱负相关） |
| r85 clarity=0.4, fit | **13.82 / 17.08** | **7 物理像素，corr 0.86/0.83，谐波 14/21** |
| r85 clarity=0.4, 100% | 干净 | 无 |

截图全分辨率存档：`artifacts/ui01-verification/ui01-r84.png`（无网格）、
`ui01-cl40-fit.png`（网格）、`ui01-cl40-100b.png`（100% 干净）。

**周期 7 的结论（已核实，别再当线索）**：`analyze_grid_spectrum.py` 采样步长是 2 像素
（`range(x0, x1, 2)`），所以「周期 7」是**混叠谐波**。真实基频是
`f = 0.42931937172774876` 周期/像素（周期 2.3293 px），7 px 只是 ≈3 个基周期处
局部自相关（0.92）的巧合峰值。行方向基频 `0.4289080911233307`。
**截图物理像素与 fit 帧像素 1:1**（帧矩形 x 46..1956、y 216..1489，帧宽 1910 = 画布宽）。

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
   > **结论（2026-12-05）**：这个实验设计有两处错，所以必然测不出——
   > (a) 它用了 photo_id 10 的几何（quarter_turns=1 → `fit_rotated`），
   > 而真实 r85 是 **photo_id 3**、framing 中性（quarter_turns=0）→ 走
   > `scale_window_detail`；(b) 它只量了 **RGB**，而缺陷在 **alpha 通道**
   > （RGB 被 `pa` 归一过所以是对的）。两个 diag 测试已删除，
   > 换成 §8 的四条回归测试。
4. **手势/队列/前端帧处理**：fit 与 100% 走同一 canvas 显示链路；网格在帧数据里
   （100% 同链路干净）。patch_queue 与本次无关。
5. **交互语义 bug 已修掉一批**（不是本问题但同会话暴露）：setView 同值短路、
   换图残留工具态、预览 15s 超时自救——都在 `91fa565`。
6. **（新）显影输入的周期性 pattern**：与本问题无关。缺陷是纯几何的——预测 alpha
   图样（只由 3000→1910 / 2000→1273 的跨度算得）与实机截图主频**逐位相同**，
   不需要任何源数据内容参与。
7. **（新）max_pixels 预算与分带截断**：`process_core` 的 `bounds` 用的是
   **整幅源图** `(image.width(), image.height())`，不是带 footprint，所以邻域结果
   与分带无关。`fit_band_rows(1910, …)` 每带约 67 行也不影响。
8. **（新）完整 plan stage（PointOps/曲线/混色）**：与本问题无关。缺陷在
   `SampleStage` 之后的带聚合步骤；§8 的回归测试只用 `SampleStage::NONE` 就复现并修好。

## 4 · 剩余疑点（按嫌疑排序，这是接手后的工作清单）

> **全部四条均已收口（2026-12-05）**，保留原文供追溯。

1. **真实显影输入 vs 合成噪声**（最可疑）。真实链路喂给 fit_rotated 的
   `input` 是 **CIRAWFilter 显影输出**，不是我的合成噪声。若显影输出本身带
   周期性 pattern（demosaic 残留、行噪声），clarity 的 fine(2px)−coarse(12px)
   带通可能在**真实数据**上放大它，而合成噪声测不出。→ **建议第一步**：离线把
   显影中间产物导出成 fixture（服务层加临时 dump，或用 `LUMICRAFT_AUTOOPEN` +
   前端帧转储），把**真实源数据**喂进 diag 测试复现。
   > **结论：排除。** 合成数据完全足够复现——真因是几何权重，与输入内容无关。
   > 这条也印证了原「合成数据复现失败就别再变体」的策略当时**用错了方向**：
   > 缺的不是真实数据，是量错了通道 + 走错了代码分支。
2. **plan 链路的完整 stage**。真实预览走 `execute_plan`/`execute_full_band_with`
   （含 PointOps/curves/mix 的 SampleStage），我的测试只传了 `SampleStage::NONE`
   + detail。r85 的档案含曝光/色温/亮度/自然饱和度 25/曲线(端点 2900)/渐变——
   应把完整 snapshot 喂进去复现（`RenderPlan::compile(&ImagingSnapshot, target)`）。
   > **结论：排除。** 缺陷位于 stage 之后的带聚合；`SampleStage::NONE` 即可复现。
3. **前端 fit 请求参数与帧尺寸没核实**。日志显示 fit 帧=1910×1273，但按成片
   2592×1944 fit 进 1910×1273 画布推算应为 1697×1273——**1910 说明 fit_extent
   用的是 G 全图尺寸或 previewTarget 的 grid 有别的语义**，与设计（fit 视图=
   成片 O 适窗）可能不一致。先在 `prod_preview`/`previewTarget` 两侧打印请求
   与 out 尺寸，弄清 fit 帧里图像区域的实际矩形（顺带解释黑边）。
   > **结论：排除，前端与几何都没错。** 存档库里 **photo_id 3** 的 r85 裁框是
   > **3000×2000**（不是 photo_id 10 的 2592×1944），
   > `fit_extent((3000,2000), 1910, 1376) = (1910,1273)` 与日志帧尺寸**完全一致**，
   > 无黑边、帧宽 = 画布宽。日志画布 1910×1376，帧 1910×1273。
4. **max_pixels 预算与分带**。fit_band_rows 按预算算带高（ow=1910 → 约 65 行/带），
   真实请求的 max_pixels 若不同，分带不同；`take_window_detail` 的邻域窗口在
   **带 footprint 边界**截断（每带 65 行、halo 12），测试同码未复现，但真实
   max_pixels/带高组合可能触发。打印真实请求的 max_pixels 与 band 高度。
   > **结论：排除（原文描述不成立）。** 见 §3.7：`process_core` 的 bounds 是整幅源图。

**定位策略提醒**：~~网格周期 7 太具体，一旦哪个环节复现出 7 或其倍数周期，
从那里往下查就是了。~~ **（已作废：7 是 2px 采样混叠出来的，见 §2）**
反过来，任何「合成数据复现失败」的实验不要再做变体——缺的一定是真实数据或真实参数。
> **补充教训**：真正的定位钥匙是「**同一组数字同时出现在预测与实测里**」——
> 这里 `820/1910` 与 `546/1273` 两个主频逐位相同，直接锁死到
> `scale_window_detail` 的权重表，而不是继续做输入数据变体。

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
  `cargo test -p lumicraft-core diag_fit -- --ignored --nocapture`
  （**注：两个 diag 测试已删除**，换成 §8 的回归测试，普通 `cargo test -p lumicraft-core` 即覆盖）。
- 常量：fit 帧日志在 `artifacts/tauri-editing-pipeline/logs/production.jsonl`
  （`ipc` 行有请求参数与帧尺寸）。存档库：
  `~/Library/Application Support/app.lumicraft.prototype/workspace/lumicraft.edits.sqlite3`。
  > **更正**：出问题的 r85 是 **photo_id 3**（`source_path=.../datasets/raw-samples/_DSC3073.NEF`，
  > sha256 `34d33177…72c5`，与日志一致；framing 中性、crop (600,400,3000×2000)、
  > clarity 0.22）。**photo_id 10** 是 `T12_landscape_retry.NEF`、r13、
  > 旧 C06 构图（90° 旋转 + 2592×1944），上一位把两者搞混了。

## 6 · 已经交付的修复（91fa565，别重复做）

- `setView` 同值点击也重新取帧；裁剪工具下禁用适窗/100%。
- 换图重置工具态回「调整」（修「换图画面没跳转」的观感）。
- `requestPreview` 15s 超时自救（IPC 断链显式报错并可自愈）。
- panel.js 圆盘入组、patch_queue 重写、导出对话框、dev 隔离——见 implementation-log。

## 7 · 给接手人的直接建议

1. ~~先把 `/tmp` 三张截图抢救进 `artifacts/ui01-verification/`。~~ **已做**（本会话）。
2. ~~按 §4 顺序做实验；每做完一个在 §3 或 §4 标注结论。~~ **四条全部收口，见 §3/§4/§8。**
3. 伪影修复属于 C05 能力域（B11/B12 未测项被 UI01 真机验收暴露），**用户已明确
   同意在 UI01 change 内修复、不新开 change**；修完把增量规范并入
   `openspec/specs/basic-adjustments/spec.md` 时注明 B11/B12 补测。
   > **状态：Rust 侧已修（`crates/lumicraft-core/src/exec.rs`，未提交）**，
   > 增量规范并入 `openspec/specs/basic-adjustments/spec.md` 仍**未做**。
4. 用户验收口径：修复后 5568×3712 真照片 fit 视图 clarity ±40 不得有可见规则网格；
   修不清就如实写 untested，不得放宽判据冒充通过（AGENTS.md 红线）。
   > **状态：单测层已满足**（`fit_with_detail_keeps_opaque_alpha_on_the_r85_geometry`
   > 等四条）。**真机复验未做**（本次会话被禁止启动桌面应用 / 重建 `apps/desktop/**`），
   > 仍需下一位在真 GUI 上确认一次，才能把 T08 标成通过。

## 8 · 2026-12-05 结论（已定位并修复）

### 根因

`crates/lumicraft-core/src/exec.rs` 里 `scale_window_detail`（旧 ~1172–1196）与
`fit_rotated`（旧 ~895–922）都把「源像素 → 输出单元」的权重表建成**单值散射**：

```rust
for (ox, span) in col_spans.iter().enumerate() {
    for (sx, weight) in weights(span) { col_of[sx] = (ox as u32, weight); } // 后写覆盖前写
}
```

非整数缩放比下，相邻两个输出区间**共享**边界那个源像素（`floor(u1)`），
单值表只把它记给后一个区间 → 每个输出单元的权重和变成 `(floor(u1) − u0)/len`
而不是 1（**破坏单位分解**）。`write_band_output`（exec.rs ~1241）又把累加出的
预乘 alpha **原样**写成输出 alpha（`data[o+3] = pa`，未归一），于是 fit 帧
alpha 随 `frac(u0)` 在 0.36–1.0 之间起伏；`to_srgb8(AlphaHandling::Keep)`
（`crates/lumicraft-io/src/output.rs:78`）把 alpha 线性透传，前端 `putImageData`
把半透明帧盖在深色页面上 → 整幅**乘性**规则网格。

**为什么只在 clarity ≠ 0 的 fit 出现**：clarity = 0 → `plan.neighborhood_ops()`
返回 `None` → 走 `scale_window`（gather 累加，权重正确）；clarity ≠ 0 → 走
`scale_window_detail`（buggy scatter）；100% → `take_window_detail`
（alpha 原样透传）→ 干净。三种症状与报告完全吻合。

**为什么裁剪工具视图是「泛白的格子」**：裁剪视图同样走 `RenderTarget::Fit`
（`apps/desktop/src-tauri/src/production.rs:835`），同一份 alpha 网格叠在棋盘格示意上。

### 证据

- r85（photo_id 3）framing **中性** → 走 `scale_window_detail`，**不是** `fit_rotated`。
- `fit_extent((3000,2000), 1910, 1376) = (1910,1273)`，与日志帧尺寸逐位一致。
- 预测 alpha 主频（纯几何算得，无源数据参与）vs 实机截图残差主频：
  列 `0.42931937172774876` / `0.42931937172774876`（k=820/1910）；
  行 `0.42890809112333073` / `0.42890809112333073`（k=546/1273）。**逐位相同。**
- 平坦背景区预测 alpha 与截图灰度 **corr 0.98**，均值比 0.972。
- 预测 alpha 范围：列 0.3667..1.0、行 0.3640..1.0；实测格子亮度 44..238/255。
- 复现脚本：`artifacts/ui01-verification/verify_alpha_grid_hypothesis.py`。

### 修复

`exec.rs` 新增 `ScatterMap`（两个槽位，fit 只缩不放 ⇒ 一个源像素至多被两个**相邻**
输出区间覆盖，因为包含区间 `(sx/len − 1, (sx+1)/len)` 长度 ≤ 2），
两个调用点改为把每个源样本散射到**全部**目标单元，恢复「每输出单元权重和 = 1」。
`scale_window` / `take_window*` 未受影响；未改参数 `key`、未改 op 列表，
预览与导出仍共用同一份成像计划。

### 测试（`cargo test -p lumicraft-core` → 171 passed / 0 failed；`tests/c05_reference.rs` 7 passed）

- `scatter_map_is_a_partition_of_unity`：8 组 (src,dst) 比值，每输出单元权重和 = 1（±1e-9）、
  每源像素被分掉面积 `Σ w·len` = 1（±1e-9）。
- `fit_with_detail_keeps_opaque_alpha_on_the_r85_geometry`：5568×3712 合成源 +
  r85 真实裁框，clarity 0.22 → 输出 1910×1273 且 `max |alpha − 1| ≤ 1e-9`。
- `fit_with_identity_detail_equals_plain_fit`：`scale_window_detail`（默认邻域）
  与 `scale_window` 逐通道一致（≤1e-6）。
- `rotated_fit_with_detail_keeps_opaque_alpha`：quarter_turn=1 + 裁框 + clarity 0.4
  的 `fit_rotated` 同样保持不透明。
- 两个 `#[ignore]` 诊断测试已删除。
- `cargo fmt --all -- --check`、`cargo clippy -p lumicraft-core --all-targets -- -D warnings`、
  `cargo clippy -p lumicraft-service --all-targets -- -D warnings`、
  `cargo test -p lumicraft-service`（89 + 3 + 6 + 14 + 5 + 4 + 2 + 13 passed）均绿。

### 仍未测（untested，如实记录）

- **真 GUI 复验**：本次会话被要求不启动桌面应用、不重建 `apps/desktop/**`，
  所以「5568×3712 真照片 fit + clarity ±40 无可见网格」**只在单测层证明**。
- 回归测试的源图是**合成渐变+噪声**，不是真实显影输出（缺陷是纯几何的，理论无关）。
- 跨二进制 1-LSB 浮点编译差（C05 交接已记录）未在此复测；
  像素判据仍须同上下文自比。
- 增量规范尚未并入 `openspec/specs/basic-adjustments/spec.md`（B11/B12 补测标注未写）。
- 修改未提交（按要求留在工作区）。
