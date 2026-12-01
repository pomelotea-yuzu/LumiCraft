# 任务 · C01 基础调色圆盘验证

提案已复核并获授权实施。原型、机械验证与本人实图验证全部完成，C01-01～05 通过；待归档。逐场景状态见 [implementation/verification.md](implementation/verification.md)。

## 0. 独立审阅

- [x] 0.1 由用户指定的非作者 Agent 完成首审，见 [review.md](review.md)。
- [x] 0.2 作者已按用户要求改为单人验证并更新[审阅回应](review-response.md)；非作者复核本版并将结论写入 [review.md](review.md)（第二轮复核：收敛）。

## 1. 原型与机械验证

- [x] 1.1 创建 `apps/adjustment-dials-proto/`、本地静态入口与复跑说明；固定两组视口、滑块位置／行为、焦点、参数状态和实图渲染，保留布局、A 独有标识和六滑块键盘步进／长按计次检查（C01-03）。
  - 证据：原型、A/B 同规格控件、布局与标识对照按钮、README 复跑说明已就位；Chromium 预演在 1120×720 iframe 下 `fitsBaseline=true`，Safari light／color 布局已导出（color 逐项相等，light 归一后相等）；键盘箭头已修复，Safari 六滑块 A/B 的 0→±1 与长按计次齐全，值序列到 ±100 未越界。
- [x] 1.2 落地三只圆盘、轴标签、拖动、端点、取消和圆盘／滑块联动；逐盘回放正反单轴、斜拖、非中性偏心起点、死区／量化、拖回起点、单轴饱和及 `pointercancel` 与 `Escape` 两条取消路径（C01-01、C01-02）。
  - 证据：`node --test apps/adjustment-dials-proto/tests/*.test.mjs` 31/31 通过（HEAD `938124c`），见 [implementation/verification.md](implementation/verification.md) §1。
- [x] 1.3 固定六项正反实图区域判据，跑两组中性与混合值的同值像素对照；在实际 Mac 留 A 圆盘、A/B 滑块松手前的提交帧和最终帧，记录环境与复跑步骤（C01-03）。
  - 证据：判据、像素对照与帧记录已在代码与合成夹具上验证通过；两张真图在 Chromium／脚本预演中区域判据 12/12、同值像素 `maxDiff=0`、松手前帧哈希互异；`_DSC6640` 需手动填 16×16 亮区与平均色差更大的低饱和区，见 [implementation/verification.md](implementation/verification.md) §2.5。Safari 本人实测判据、像素与布局；机械包累计 1318 帧（`pre-release` 357／互异 911）、A 圆盘 9 次与 A/B 滑块 62／54 次拖动，键盘 `keyStep` A 73／B 74、`autoRepeat` A 175／B 309，六滑块 A/B 的 0→±1 齐全，值序列到 ±100 未越界，见 §2.6。

## 2. 对照与交接

- [x] 2.1 用固定样片和共同视觉参考，由开发者本人跑 3 个任务 × A/B 两种模式；记录粗调与精调终点、操作和返工，确认六次都能精调达标（C01-04）。
  - 证据：六次均 `finePass=true`，逐盘终值与操作见 [implementation/verification.md](implementation/verification.md) §3；记录在 `artifacts/adjustment-dials/manual-2026-12-01/{light,color}/runs.jsonl`。
- [x] 2.2 在 `implementation/verification.md` 分列场景结果、逐盘 C05 建议与归档资格；注明本人实测、A 独有标识，只描述本次记录，保留失败与未测／受阻原因（C01-05）。
  - 证据：§3 三行、C05 复测项与归档资格已填；返工栏按记录写“未记录”；C05 列由 Agent 按运行记录整理，待开发者确认。
- [x] 2.3 运行仓库门禁；机械场景、本人实机实图对照、报告及门禁均满足才申请归档。无需招募，不以源码、合成回放或报告代替实图验证。
  - 证据：2026-12-01 `./scripts/check.sh` 全量通过；0.1/0.2 复核已完成，剩余为归档流程。
