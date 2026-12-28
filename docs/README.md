# LumiCraft 文档

## V4 规划

从 [V4 规划进度](product/v4-positioning.md#规划进度)继续。[57 项使用需求](product/v4-positioning.md#首轮清单)和 [52 项版本方向](product/v4-positioning.md#第一轮讨论)分别编号。当前讨论 [Change 规划草案](engineering/v4-change-plan.md)中的首包范围与交付顺序。

- [界面走查与讨论](product/v4-ui-walkthrough.md)按九个使用场景整理反馈和建议，可按图号对照本机截图。
- [问题与需求随记](engineering/v4-issues-and-requirements.md)保留 47 条记录的复现条件、源码位置和验证范围。[工程问题汇总](product/v4-positioning.md#工程问题)按影响归类。
- [工程审计与改进计划](engineering/v4-engineering-audit.md)记录 V4-18 前后的工程问题。[FIX10 · 工程可靠性与源码拆分](../openspec/changes/archive/2026-12-28-fix-engineering-reliability-and-split-modules/proposal.md)收录现行基线复核和本次处理范围。
- [活动提案](../openspec/changes/README.md#活动提案)记录已进入具体设计的 Change。

## V3 产品与调研

V3 之前的资料保留在原位置，不列入当前索引，也不作为设计、实施或验收依据。

- [V3 规划进度](product/v3-positioning.md#规划进度)汇总已确认的规划和交付记录。
- [产品定位与规划草案](product/v3-positioning.md)列出已确认的创作重点、离线使用要求和五组共 20 个功能模块。
- [UI 与交互设计基准](product/v3-positioning.md#第三块-ui-与交互)记录已确认的 V3 原型、三个工作区的布局与操作反馈，以及待细化的交互。
- [画质与算法规划](product/v3-positioning.md#第四块-画质与算法)从 RAW 显影起点讲到人像精修、合成与输出，列出各项画质取舍和评估方法。
- [性能与技术架构](product/v3-positioning.md#第五块-性能与技术架构)记录[13 项规划决定](product/v3-positioning.md#第五块性能与架构取舍)，区分优化目标、实测数据和待验证的画布方案。
- [Apple 图像处理与 AI 接口](research/2026-12-15-apple-imaging-apis.md)汇总官方接口、本机样片结果与待验证的技术选择。
- [实时预览性能调研](research/2026-12-15-preview-latency.md)区分照片生成慢与控件响应慢，记录曝光调整时工作图缓存失效的影响。

## V3 开发与交付

- [第六块 · Change 规划](engineering/v3-change-plan.md)记录单张修图到整组出片的范围与依赖。当前设计与任务见[活动提案](../openspec/changes/README.md#活动提案)。
- [V3 开发流程](development/workflow.md)说明 Change 如何设计、审阅、验证和交付。
- [开发目录](development/README.md)说明源码、测试输入、构建缓存和本机产物放在哪里。
- [Change 索引](../openspec/changes/README.md)保留 V3 归档入口，[能力规范](../openspec/specs/README.md)记录当前生效的能力。
