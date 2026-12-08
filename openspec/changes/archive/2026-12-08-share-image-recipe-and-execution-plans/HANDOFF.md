# C30 · 共享成像配方与两层计划 · 交接

日期：2026-12-08。状态：**核心架构、正式入口、帧协议与定向验证完成，全量门禁 `all gates: ok`；T12 正式 Release 真 GUI 主路径通过**。C30-01～04 的自动化与真机主路径有证据；本 Change 不替代 C24 正式安装包放行，也不改判其他 Change 的未测状态。

## 交付内容

- 目标无关 `ImageRecipe` 成为唯一成像解释；`RenderPlan` 退为由配方编目标的两层计划，同一配方编 Fit／Region／Full／Fit2048 身份恒定、目标身份独立；冻结目标描述在解码后核对实际工作图尺寸，不符拒绝，不重绑网格。
- `StepContract` 注册算子域、源分支、依赖、足迹、临时量与取消边界，阶段诊断从契约派生；类型化复合步骤（RGB 立方表 + 线性辅助 RGBA + 独立覆盖度）在曲线后、混色前的共享 S 坐标接缝生效，点快路、源块、反投与行带共用一份分派。
- 正式入口收紧：单张出票从同锁账本确认值派生并拒陈旧镜像；预览入队前复核视图／编辑代次；并排比较按会话／侧别／意图单次接纳，逐帧改紧凑二进制 RGBA8（带归属元数据），不再逐帧编码 PNG；批项终态重试在改回执前重建同身份计划核对。
- V1 语义、旧档、参数 key、显影键与旧成像次序不变；BR01 冻结表与 C05 冻结表逐位一致。

## 证据

- 门禁：`./scripts/check.sh` = `all gates: ok`。
- 核心：`crates/lumicraft-core/tests/c30_composite.rs` 3/3（独立参考覆盖三线性插值、蒙版内外、半透明、工作高光、Region/Full/Fit、旋转反投与 Full 分带）；core 全量 211 + BR01 2 + C05 7 通过。
- 服务：`crates/lumicraft-service/tests/c30_recipe_and_plans.rs` 4/4；`frame::tests::compare_frame_*` 2/2；`c26_variants.rs` 4/4。
- T12 真 GUI：构建 `artifacts/c30-verification/bin/lumicraft-desktop-proto-c30`（sha256 `64f9548b6bfb5d6da40006de034965899c8f7481f9a13a707b7b6d6e269f0ac2`）；记录 `artifacts/c30-verification/t12/gui.json` **24/27**。旧效果跨构建与 C26 T15 参考 `1827×1484` 同目标 RGB 最大差 `[0,0,0]`、alpha 相等；适窗与 RAW 非零偏移 100% 有效帧；并排两侧 22,258 个差异像素且不写当前方案指针；用左侧续修回到 B，B 出片独立读回哈希 `2d7454…` 与参考不同；试用「应用」推进确认（B 修订 6→20）。
- 判据摘要：[implementation/01](implementation/01-c30-summary.md)。脚本 `~/Developer/tools/uiauto/c30_t12.py` 在用户工具目录，不入库。

## 支持边界与未测

- T12 三项未过均为脚本对界面语义的误判：「试用中」是风格／预设试用状态（「风格」页），不是「调整」页改滑块；该隔离数据根预设表为空，此 GUI 路径不适用。C30-04 试用归因由 T11 有界屏障自动化覆盖，不依赖 GUI 风格试用；不构成成像／身份判据失败。
- 真实 `.cube` LUT 与真人确认分析供给属 C13／C14；C30 只以夹具证明共同接缝。
- 区域足迹收窄、依赖重算、分块融合与执行内缓冲复用属 C31；本 Change 只确立契约。三类任务统一准入属 C32；复合负载性能由 C23 收口，正式包由 C24 放行。
- 故障交错、迟到回执与重试矩阵以 T09～T11 可控自动化为准，不在 GUI 重演。

## 接手点

- C13：`ImageRecipe::compile_with_composite` 是真实资源进配方的窄入口；服务侧须从确切修订独立推导 `AnalysisRequestKey` 与复合覆盖度，附件不能自证。
- C14：`compile_with_analysis_and_composite` 叠加确认分析；恢复与持久化仍属 C14。
- C31：`StepContract.footprint/uses_temp/cancel_boundary` 与 `TargetDescription` 是足迹收窄、融合与缓冲的落点；只确立契约，未提前优化。
- 增量规范已并入 [macos-image-pipeline](../../../specs/macos-image-pipeline/spec.md) 与 [export-workflow](../../../specs/export-workflow/spec.md)，保留原场景号与历史结论。
