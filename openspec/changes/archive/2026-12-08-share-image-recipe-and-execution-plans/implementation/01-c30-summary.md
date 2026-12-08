# C30 · 实现摘要

状态：核心配方／两层计划、算子契约、复合接缝、正式入口与帧协议已落地；全量门禁 `all gates: ok`。
T12 一轮正式 macOS Release 真机串联由自动化脚本跑通（24/27），未过三项是脚本对「试用」按钮
语义的误判，与本 Change 判据无关；试用归因由 T11 有界屏障自动化覆盖。本记录只写判据、状态与证据路径。

## 改动落点

- `lumicraft-core/src/plan.rs`：目标无关的 `ImageRecipe` 成为唯一成像解释，`RenderPlan` 退为由配方编目标的两层计划；`TargetDescription`／`ResolveError` 冻结目标并核对落实；`PlanStep::contract()`／`StepContract` 注册算子域、源分支、依赖、足迹、临时量与取消边界，`stages()` 从契约派生。
- `lumicraft-core/src/composite.rs`（新）：类型化复合步骤的 RGB 立方表、线性辅助 RGBA 与独立覆盖度，含形状／内容／请求键校验、并存额度与三线性采样。
- `lumicraft-core/src/exec.rs`：曲线后、混色前的共享 S 坐标接缝施加复合，`apply_color(_rgba)` 全路径带 S 坐标；点快路、源块、反投、Fit 行带与 Full 分带走同一分派。
- `lumicraft-service`：单张出票改从同一锁内账本确认值派生并拒绝陈旧镜像；预览入队前复核视图／编辑代次；并排比较增加开场代次与原激活复核，逐帧改紧凑二进制 RGBA8（带会话／侧别／意图）；批项终态重试在改回执前重建同身份计划核对。
- `apps/desktop/src/production.js`：并排比较按二进制帧解码，成功／拒绝／绘制前复核会话、侧别、意图，1:1 对设备像素绘制，不再逐帧解码 PNG。

## 判据 → 状态 → 证据

- `C30-01` 正式目标与并排画布实际消费统一计划 — **pass**。同源配方编 Fit／Region／Full／Fit2048 身份恒定、目标身份独立；同尺寸不同目标标签仍不同；代次变化不改身份。证据 `crates/lumicraft-service/tests/c30_recipe_and_plans.rs`（4/4）。并排帧协议与归属字段见 `frame::tests::compare_frame_*`（2/2）与 `c26_variants.rs`（4/4）；真机双侧二进制帧 22,258 差异像素见 T12 `gui.json`。
- `C30-02` 复合输入在同一算子链按声明生效 — **pass**。独立参考按非对称夹具计算，覆盖内部三线性、蒙版矩形内外、半透明与工作高光、Region/Full/Fit、旋转反投与 Full 分带；非法形状／内容／分析输入明确拒绝；换内容改身份、换目标不改身份。证据 `crates/lumicraft-core/tests/c30_composite.rs`（3/3）。
- `C30-03` 分层不改旧档与旧成像结果 — **pass（自动化部分）**。BR01 冻结合成表 V1 同目标逐位一致（`br01_reference.rs` 2/2），C05 冻结表 7/7，`ImagingSnapshot` 身份/显影键无引用一致；目标分层读用前后一致见 `c30_recipe_and_plans.rs`。跨构建正式 Release 对照见 T12（未测）。
- `C30-04` 回执、确认与冻票分别归原身份 — **pass（自动化部分）**。单张从账本确认值派生并拒陈旧镜像；预览入队复核代次；比较按会话／侧别／意图单次接纳；批项重试重建计划核对身份。证据 `variant_flow.rs`／`preview_flow.rs`／`compare_flow.rs`／`batch_export.rs` 内定向断言及全量门禁。显式分析附件的真实供给与 GUI 阶段取证见 T12（未测）。

## 门禁

- `./scripts/check.sh`：`all gates: ok`（hygiene、fmt、clippy `-D warnings`、cargo test、node 109 项）。
- 新增测试文件：`c30_composite.rs`、`c30_recipe_and_plans.rs`，及 `frame.rs` 比较帧单元测试。

## T12 · 正式 Release 真 GUI（自动化取证）

- 构建身份：`artifacts/c30-verification/bin/lumicraft-desktop-proto-c30`，sha256 `64f9548b6bfb5d6da40006de034965899c8f7481f9a13a707b7b6d6e269f0ac2`。
- 记录：`artifacts/c30-verification/t12/gui.json`，**24/27 passed**；脚本 `~/Developer/tools/uiauto/c30_t12.py`（用户工具目录，不入库）。
- 通过的关键判据：旧库升级并接回第 123 版编辑；旧效果出片跨构建与 C26 T15 参考 `1827×1484` 同目标 RGB 最大差 `[0,0,0]`、alpha 相等；适窗与 RAW 非零偏移 100% 有效帧；另存 B 并独立确认 EV 0.95；并排两侧 22,258 个差异像素且不写当前方案指针；用左侧续修回到 B、B 出片独立读回哈希 `2d7454…` 与参考不同；正式批导出片成功。
- 未过三项均为脚本对界面语义的误判，不构成产品判据失败：「试用中」是**风格／预设试用**的状态（`style_controller.js`，位于「风格」页），不是「调整」页改曝光滑块的状态；该隔离数据根（从旧库复制）预设表为空，风格试用这条 GUI 路径本就不适用。「应用后确认推进」实际通过（B 修订 6→20）。
- C30-04 的试用归因（慢准备后推进代次→旧帧丢弃、成功与错误同门禁交付）由 T11 有界屏障自动化覆盖，不依赖 GUI 风格试用。

## 未测（不写成 pass）

- 真实 LUT（`.cube`）与真人确认分析供给属 C13／C14；C30 只以夹具证明共同接缝。
- 性能复合负载由 C23 收口，正式包放行由 C24。

## 接手点

- C13：`ImageRecipe::compile_with_composite` 是真实资源进配方的窄入口；服务侧需从确切修订独立推导 `AnalysisRequestKey` 与复合覆盖度，附件不得自证。
- C31：`StepContract.footprint/uses_temp/cancel_boundary` 与 `TargetDescription` 是足迹收窄、融合与执行内缓冲的落点；本 Change 只确立契约，未收窄范围或分块优化。
- C14：确认分析结果经 `compile_with_analysis_and_composite` 叠加；恢复与持久化仍属 C14。
