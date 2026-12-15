# LumiCraft V3 文档

从用户确认的方向开始规划。V3 之前的资料保留在原位置，不列入当前索引，也不作为设计、实施或验收依据。

## 产品与调研

- [继续上次讨论](product/v3-positioning.md#规划进度)查看当前模块、尚未回答的问题和后续讨论顺序。
- [产品定位与规划草案](product/v3-positioning.md)列出已确认的创作重点、离线使用要求和五组共 20 个功能模块。
- [UI 与交互设计基准](product/v3-positioning.md#第三块-ui-与交互)记录已确认的 V3 原型、三个工作区的布局与操作反馈，以及待细化的交互。
- [画质与算法规划](product/v3-positioning.md#第四块-画质与算法)从 RAW 显影起点讲到人像精修、合成与输出，列出各项画质取舍和评估方法。
- [性能与技术架构](product/v3-positioning.md#第五块-性能与技术架构)记录[13 项规划决定](product/v3-positioning.md#第五块性能与架构取舍)，区分优化目标、实测数据和待验证的画布方案。
- [Apple 图像处理与 AI 接口](research/2026-12-15-apple-imaging-apis.md)汇总官方接口、本机样片结果与待验证的技术选择。
- [实时预览性能调研](research/2026-12-15-preview-latency.md)区分照片生成慢与控件响应慢，记录曝光调整时工作图缓存失效的影响。

## 开发与交付

- [第六块 · Change 规划](engineering/v3-change-plan.md)优先[解决修图卡顿](engineering/v3-change-plan.md#61-先解决修图卡顿)，仍不跟手就试换方案。其余 Change 留待实机复测后再讨论。
- [V3 开发流程](development/workflow.md)说明 Change 如何设计、审阅、验证和交付。
- [开发目录](development/README.md)说明源码、测试输入、构建缓存和本机产物放在哪里。
- [Change 索引](../openspec/changes/README.md)与[能力规范](../openspec/specs/README.md)仅列 V3 条目。
