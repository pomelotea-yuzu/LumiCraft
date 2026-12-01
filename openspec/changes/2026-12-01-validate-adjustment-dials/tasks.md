# 任务 · C01 基础调色圆盘验证

提案已复核并获授权实施。原型与机械验证完成，本人实图对照未开始；开发者本人可独立执行全部验收，使用[验证计划](verification-plan.md)的任务、回放值和记录模板。逐场景状态见 [implementation/verification.md](implementation/verification.md)。

## 0. 独立审阅

- [x] 0.1 由用户指定的非作者 Agent 完成首审，见 [review.md](review.md)。
- [x] 0.2 作者已按用户要求改为单人验证并更新[审阅回应](review-response.md)；非作者复核本版并将结论写入 [review.md](review.md)（第二轮复核：收敛）。

## 1. 原型与机械验证

- [ ] 1.1 创建 `apps/adjustment-dials-proto/`、本地静态入口与复跑说明；固定两组视口、滑块位置／行为、焦点、参数状态和实图渲染，保留布局、A 独有标识和六滑块键盘步进／长按计次检查（C01-03）。
  - 进展：原型、A/B 同规格控件、布局与标识对照按钮、README 复跑说明已就位；`layout-record.json` 等对照件待在 Mac/Safari 导出后落入 `artifacts/adjustment-dials/`。
- [x] 1.2 落地三只圆盘、轴标签、拖动、端点、取消和圆盘／滑块联动；逐盘回放正反单轴、斜拖、非中性偏心起点、死区／量化、拖回起点、单轴饱和及 `pointercancel` 与 `Escape` 两条取消路径（C01-01、C01-02）。
  - 证据：`node --test apps/adjustment-dials-proto/tests/*.test.mjs` 29/29 通过，见 [implementation/verification.md](implementation/verification.md) §1。
- [ ] 1.3 固定六项正反实图区域判据，跑两组中性与混合值的同值像素对照；在实际 Mac 留 A 圆盘、A/B 滑块松手前的提交帧和最终帧，记录环境与复跑步骤（C01-03）。
  - 进展：判据、像素对照与帧记录已在代码与合成夹具上验证通过；两张真图在 Chromium／脚本预演中区域判据 12/12、同值像素 `maxDiff=0`、松手前帧哈希互异，见 [implementation/verification.md](implementation/verification.md) §2.5。Safari 实际缓冲、本人手动的三入口提交帧与键盘步进／长按计次仍待实测。

## 2. 对照与交接

- [ ] 2.1 用固定样片和共同视觉参考，由开发者本人跑 3 个任务 × A/B 两种模式；记录粗调与精调终点、操作和返工，确认六次都能精调达标（C01-04）。
- [ ] 2.2 在 `implementation/verification.md` 分列场景结果、逐盘 C05 建议与归档资格；注明本人实测、A 独有标识，只描述本次记录，保留失败与未测／受阻原因（C01-05）。
- [ ] 2.3 运行仓库门禁；机械场景、本人实机实图对照、报告及门禁均满足才申请归档。无需招募，不以源码、合成回放或报告代替实图验证。
