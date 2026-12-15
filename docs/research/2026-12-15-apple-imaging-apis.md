# Apple 公开接口能为 LumiCraft V3 做什么

2026-12-15 · macOS 原生能力调研，供[产品规划](../product/v3-positioning.md)讨论。依据为 Apple 公开开发资料、当前 SDK 与本机样片，未引入第三方模型或服务。

**建议先用系统能力做 RAW 显影、人物与物体选择、辅助选片。** 人像精修还要解决皮肤与五官的精细分区、纹理保留和局部修复。对生成式消除、扩图等任务，先确认外部服务能否保留选区外的原始画面，再决定是否接入。

## 本机实际查到的结果

环境为 Apple Silicon、macOS 27.2.1、macOS SDK 27.3。临时程序直接调用系统接口，原片只读，结果仅记录汇总数据。未下载模型，未上传图片。

| 检查对象 | 实际结果 | 可以得出的结论 |
| --- | --- | --- |
| 4 张 NEF、1 张 CR3 | `CIRAWFilter` 对每张均返回解码器 7、8、9，默认 8。用默认解码器在原始尺度渲染中心 128 × 128 区域，5 张均读到非空、有变化的像素 | 系统可显影这些样片的局部。未测 RAW 9 出图、整张导出及所有相机型号 |
| 同一组 RAW | 默认解码器报告 5 张均可调高光恢复、亮度和色彩降噪。镜头校正仅在其中 3 张 NEF 上可用 | 应按照片和解码器查询属性，避免显示对当前照片无效的调节项 |
| 1 张 HEIC | Image I/O 从主图未读到深度、视差、人像蒙版或皮肤、头发、牙齿、眼镜、天空蒙版 | 单凭 HEIC 后缀无法判断是否包含可用蒙版 |
| 交互式选区 | `GenerateIterativeSegmentationRequest.assetStatus` 返回 `notReady` | 本机此次没有进行实际分割，暂不判断发丝边缘和响应速度 |
| 系统语言模型 | `SystemLanguageModel.default.availability` 返回 `unavailable(.deviceNotEligible)` | 本次无法使用，原因未定位。不能据此推断这台 Mac 上所有本地 AI 均不可用 |

**运行环境影响探测结果。** 受限环境中 `CIContext` 创建失败，无法以该次读取判断成像。上表的像素结果来自同机正常权限下的独立进程。两种环境返回的相机型号名称条目数分别为 917 和 942，RAW 9 列表均为 69 项。产品判断以单张文件的查询和实际渲染为准，数量不作为兼容承诺。

## RAW 与实时预览

[CIRAWFilter](https://developer.apple.com/documentation/coreimage/cirawfilter) 可读取相机传感器数据并按文件查询解码器和调整项。[WWDC26 的 RAW 9 说明](https://developer.apple.com/videos/play/wwdc2026/305/)介绍了用 Core ML 联合处理去马赛克与降噪。检查当前图像的 `supportedDecoderVersions` 后可显式选择版本 9。此时色彩降噪由模型自动处理，旧的细节和摩尔纹调节也不再适用。

**底图质量与交互速度可以分开观察。** 可先对同一张高感原片比较 RAW 8 和 9 的发丝、织物、暗部色斑，再比较首次打开和连续拖动的响应。若高质量显影耗时较长，可评估后台准备底图，避免每次拖动都从头开始显影。

[Core Image](https://developer.apple.com/documentation/coreimage) 可组合内置和自定义滤镜。[Apple 的交互预览建议](https://developer.apple.com/videos/play/wwdc2026/305/?time=559)针对两种负载给出了不同的做法。

- 反复编辑同一张照片时，用 `scaleFactor` 匹配显示尺寸，每个视图复用一个 `CIContext`，启用 `cacheIntermediates` 并尝试直接绘制到 `MTKView`。
- 批量全尺寸导出时，每张图通常只渲染一次。Apple 建议对这类上下文关闭中间结果缓存，减少无用的保留。

这些是可试验的方案。评估跟手性时，可以用同一张照片观察指针到控件反馈、照片连续更新和松手后最终成像三个环节。尚未实测这些方案在 V3 中的性能。

## 选区和人像

| 想做的事 | Apple 公开能力 | LumiCraft 需要补足的部分 |
| --- | --- | --- |
| 点选某件衣服并修正边缘 | macOS 27 起的 [交互式分割](https://developer.apple.com/documentation/vision/generateiterativesegmentationrequest)能以点、矩形或涂抹开始，再用包含点和排除点修正。从点或涂抹开始时支持最多 13 个点，从矩形开始时为 11 个。首次使用需要[准备系统模型](https://developer.apple.com/videos/play/wwdc2026/237/) | 保留可编辑选区。模型未就绪、结果为空或修正点用完时仍可用画笔继续 |
| 合照中只调整其中一人 | [人物实例分割](https://developer.apple.com/videos/play/wwdc2023/111241/)可分别返回人物蒙版。Apple 演示的接口最多分出四人，拥挤时可能合并或漏人 | 关联脸和身体、允许用户改选、保护相邻人物。四人是该接口说明中的限制，V3 尚未决定产品上限 |
| 定位眼睛、嘴唇、面部和身体 | [面部关键点](https://developer.apple.com/documentation/vision/vnfacelandmarks2d)给出轮廓和五官位置，[Vision](https://developer.apple.com/documentation/vision)可检测身体姿态 | 用真实侧脸、遮挡和眼镜判断定位精度。局部形变、妆容混合、自然肤质和瑕疵修复仍需专门实现 |
| 获取头发、皮肤、牙齿、天空或深度 | [Image I/O 辅助数据](https://developer.apple.com/documentation/imageio/cgimagesourcecopyauxiliarydatainfoatindex%28_%3A_%3A_%3A%29)可读取文件携带的[语义蒙版](https://developer.apple.com/documentation/avfoundation/avsemanticsegmentationmatte/mattetype-swift.struct)与深度信息 | 对缺少附件的照片，按实际效果选择交互分割、手工修边或专用本地模型。整张照片中的部位蒙版还要与所选人物对应 |

以 **只给合照中的一人减淡眼下阴影** 为例，人物蒙版限定操作对象，眼睛关键点帮助定位。还需要排除眼球、睫毛、眼镜和遮挡物，决定局部提亮幅度并保留皮肤纹理。判断效果时应看人脸是否自然，以及另一人和背景有没有被误改。

## 选片、图像理解与外部服务

- **辅助选片**可以用 [Vision 的图像分析接口](https://developer.apple.com/documentation/vision)比较照片相似度、计算[美学评分](https://developer.apple.com/documentation/vision/calculateimageaestheticsscoresrequest)、评估人脸拍摄质量和定位显著区域。适合把相似照片排到一起，帮助比较表情和清晰度。保留或删除由用户决定。
- **图像理解**可以在系统支持时尝试 [Foundation Models 图像输入](https://developer.apple.com/videos/play/wwdc2026/237/)，用于图片描述或修图建议。运行前检查[可用状态](https://developer.apple.com/documentation/foundationmodels/systemlanguagemodel/availability-swift.property)，基础编辑应可独立工作。
- **专用本地模型**可用 [Core ML](https://developer.apple.com/documentation/coreml)运行。框架提供执行能力，模型权重、效果、许可、下载体积和内存需求仍需逐项评估。按需获取模型有助于控制安装包体积，也会影响首次使用体验。
- **生成式编辑**方面，[Image Playground](https://developer.apple.com/documentation/imageplayground)提供基于描述、参考图与风格的生成能力。[照片应用的清理工具](https://support.apple.com/guide/photos/remove-distractions-and-imperfections-pht5c38b77c5/mac)是面向用户的功能。本次未找到供第三方直接调用同一清理算法、按指定蒙版修复或扩图的公开接口。

**外部 API 的候选边界**是需要生成新内容的操作。建议在发送前说明服务方、上传区域和费用，优先使用足够完成任务的局部图像，失败时保留原有编辑。是否支持局部上传、服务方是否保存照片、返回结果的尺寸和色彩能否满足出片需求，留到服务选型时核实。此次未评测外部供应商。
