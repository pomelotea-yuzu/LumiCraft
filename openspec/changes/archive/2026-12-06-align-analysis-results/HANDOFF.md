# BR03 · 交接

日期：2026-12-06。任务 T01–T12 全部完成；判据 BR03-01～04 全部 `pass`，逐项证据见 [implementation/verification.md](implementation/verification.md)。增量规范并入 `openspec/specs/analysis-results/spec.md`。

## 交付

- `AnalysisRequestKey` 只绑定源身份、显影键、方向校正后的 S 尺寸、结果类型、供应者／解释版本和规格版本；修订、视口、构图与下游强度不进键。`CoverageMap` 是不可变的规范单通道 `f32` 覆盖度，栅格可稀疏于它在 S 中覆盖的整数半开矩形，x/y 尺度独立。
- S 像素中心按边缘钳制双线性取权重，矩形外为零；非法尺寸、矩形、长度、非有限值或越界权重都明确拒绝。core 不认识供应者、服务代次与平台对象。
- `RenderPlan::compile_with_analysis` 是唯一带分析绑定的窄入口：期望键由实际消费快照导出，交来的结果逐字段核对；内容与映射同时进 `imaging_id` 和 `plan_id`，`develop_key` 不变。正式入口不带绑定时三层身份与像素完全沿用旧路径。
- 服务把分析状态放在与账本、激活同一把锁下：权威确认写点在同锁比较真实上游并推进分析代次，不等 `committed` 镜像发布；同键复用、同键在途只报同一票、异键报忙不排待办；迟到成功／错误与已取出的旧代次绑定都不能进当前帧。
- 蒙版先由供应者声明尺寸、服务 checked 核算并按 Work 额度先租后分配，供应者只填有界缓冲；租约与结果随预览票的最后持有者归还。合成供应者只在 `#[cfg(test)]` 装入。

## 接手（C14／C18）

- 在 `lumicraft-core::analysis` 扩真实结果类型与解释版本；不要改采样矩形规则、身份分界或让执行侧按路径找料。人物／主体蒙版要带自己的来源与供应者版本，不用本轮的固定 EV 测试消费者冒充产品效果。
- 在服务层接实际供应者时，沿用 `AnalysisState` 的写点失效与代次复核，`install_analysis_provider_for_test` 只是隔离测试接线；确认、存档字段、重开恢复与带蒙版的出片冻结由首个实际消费 Change 定义。
- 预览消费看 `EditorService::consume_analysis_for_test` 与 `PreviewTask.analysis`／`PreviewGate::complete`；平台原生坐标、翻转、行距和缓冲只在适配层规范化，不能塞进 core。

## 边界与限制

- 只验证一类自研合成软蒙版和一个既有局部曝光消费者；不接 Vision／真实模型、人物排序与身份、关键点、深度、修边或蒙版编辑界面。
- 未做确认持久化、重开后的蒙版恢复、带蒙版的正式导出冻结与批次绑定、GUI、RAW／实机与跨构建 RGBA8 对照；不冒认 C14／C18 产品验收通过。
- 门禁 `./scripts/check.sh` 全绿（core 三个私有单测、service 七个 BR03 内部单测均通过，无 `ignore`）。本地提交状态见工作区，未 push、未打 tag。
