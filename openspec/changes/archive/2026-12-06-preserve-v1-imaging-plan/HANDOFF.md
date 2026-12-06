# BR01 · 交接

日期：2026-12-06。任务 T01–T10 全部勾选；判据 BR01-01～04 全部 `pass`，逐项证据见 [implementation/verification.md](implementation/verification.md)。增量规范并入 `openspec/specs/macos-image-pipeline/spec.md`。

## 交付

- 编译与执行接缝：`ImagingConfig::of` 一次解释快照，`RenderPlan::config()` 是执行侧唯一来源；身份仍从 `snapshot.canonical()` 派生。目标只决定取样、区域与临时量。
- 消费者已改：`exec.rs` 的点算子、取样阶段、构图；`neighborhood.rs::SourceStages::of_config`；服务的 PNG 色型判断、scratch 记账和显影缓存键。
- 测试专用合成步骤经正常编译入口走到 Full／Fit／Region／分带与中性快路；不进存档、不进身份、不进生产构建。
- 跨构建对照：普通图 1 张 + 真 RAW 3 张，独立 PNG 读回 RGB 每通道最大差 0、alpha 精确一致；同构建组合夹具的旧编排冻结参考逐样本零差。

## 接手

- BR02／C13：在 `ImagingConfig` 编译段接已校验输入，在 `SampleStage` 色彩分派消费；不要另开一套快照解释。
- BR03／C14：复用 `config.local_regions` 与 `Composition` 的源网格坐标，工作图到手后再绑定局部索引与修补供体。
- 基线产物与 GUI 取证脚本见验证记录「接缝位置与接手方式」。

## 边界与限制

- C12 原 DMG 的正式出片被既有 Q-006 阻断，已在用户授权下单独修复（`36ea1b5`）；跨构建对照使用 BR01 前同配置 Release 重建，不冒认原包。
- C12 的未通过项（干净离线首装、发布资格、B11/B12/L02、性能量测）状态不变，本轮不补做、不改判。
- 未 push、未打 tag；归档不改变以上证据状态。
