# 可选生成式处理服务选型（V3-25）

2026-12-22 · 按[V3-25 提案](../../openspec/changes/archive/2026-12-22-add-optional-generative-editing/proposal.md)与[设计](../../openspec/changes/archive/2026-12-22-add-optional-generative-editing/design.md)评估本机与外部候选。本机环境为 Apple Silicon、macOS 27.2.1（26B131）、SDK 27.3。

**结论：首版只接入一家外部服务 OpenAI GPT Image API，默认停用，用户自备 API 密钥并由系统钥匙串保存。** 规划接通消除、局部替换、生成背景与扩图四项；首次真实结果核对需在正式偏好录入凭据后完成，本轮未取得真实回执，适配器的编排与对齐用测试回执验证。Apple Image Playground 在本机不可用，记为待解决；FLUX API 只保留调研结果。

## 候选对照

| 候选 | 本机/实测情况 | 操作覆盖 | 平台、授权与接入约束 | 费用 | 数据用途与留存 | 输出与来源标记 |
| --- | --- | --- | --- | --- | --- | --- |
| Apple Image Playground / ImageCreator | 本机实测 `ImagePlaygroundViewController.isAvailable == false`，`ImageCreator()` 抛出 `notSupported`，无法验证画质或离线状态 | 公开接口接收文字、参考图、风格与尺寸偏好，未见按蒙版编辑或扩图参数 | 随系统与设备开关；本机当前不可用 | 系统能力，无按次 API 费用 | 由系统设置与 Apple 隐私条款决定；本机未启用无法核实 | 由系统生成接口返回 CGImage，无独立来源标记 |
| OpenAI GPT Image API | 只核对公开文档；无凭据，未取得真实回执 | `/v1/images/generations` 纯文本生图可做背景；`/v1/images/edits` 用图像与 PNG 蒙版做局部编辑，可承载消除、替换与扩图 | HTTPS + Bearer API 密钥，用户自建密钥；图片与蒙版为评分制计费；蒙版为提示性引导而非硬约束，必须在本机按有效覆盖融合；账号/地区与组织验证以服务端为准 | 按 token 计费：图像输入 $8/百万 token，缓存图像输入 $2/百万 token，图像输出 $30/百万 token，文本输入 $5/百万 token，缓存文本输入 $1.25/百万 token（`gpt-image-2` 标准档；2.5 两型号费率相同）。1024×1024 输出仅输出部分约 low/medium $0.01、high $0.05、xhigh $0.09、max $0.21；失败请求若已处理也可能计费 | API 数据默认不用于训练；滥用监控日志通常留存不超过 30 天，符合条件可申请零数据留存；具体以账号与地区条款为准 | 输入输出所有权归客户（Business Terms §3.1）；API 生成图像带 C2PA 内容凭证与 SynthID 水印 |
| Black Forest Labs FLUX API | 只核对公开文档与条款；无凭据，未取得真实回执 | 有专用擦除、扩图（`/v1/flux-tools/outpainting-v1`，可指定画布与参考偏移）与 Kontext 编辑 | HTTPS + `x-key` 密钥；异步提交后轮询，签名下载链接约 10 分钟有效 | 按输出百万像素或每图计费，如 FLUX Outpainting [high] 首百万像素 $0.10、FLUX Erase 首百万像素 $0.03 | API 条款 §2.b 授予 BFL 使用输入与输出训练和改进模型的权利，与本项目对外部服务的隐私预期不符 | 输出经短时签名链接取回，须自行下载保存；条款要求遵守随输出传递的技术与来源限制 |

来源：[OpenAI 图像生成指南](https://developers.openai.com/api/docs/guides/image-generation)、[OpenAI Images 编辑接口](https://developers.openai.com/api/reference/python/resources/images/methods/edit)、[OpenAI 定价](https://developers.openai.com/api/docs/pricing)、[OpenAI 数据处理](https://developers.openai.com/api/docs/guides/your-data)、[Business Terms §3.1](https://openai.com/policies/aug-2023-business-terms/)、[OpenAI 内容溯源](https://openai.com/index/advancing-content-provenance/)；[FLUX API 概览](https://docs.bfl.ai/quick_start/introduction)、[FLUX 出图与轮询](https://docs.bfl.ai/quick_start/generating_images)、[FLUX 扩图](https://docs.bfl.ai/api-reference/models/outpaint-or-extend-an-image)、[FLUX API 定价](https://bfl.ai/pricing)、[FLUX API 服务条款](https://bfl.ai/legal/flux-api-service-terms)；[Apple ImageCreator](https://developer.apple.com/documentation/imageplayground/imagecreator)、[Apple 接口调研](2026-12-15-apple-imaging-apis.md)。

## 逐操作结论

| 操作 | 首版路径 | 说明与限制 |
| --- | --- | --- |
| 生成式消除 | OpenAI `images/edits`（图像 + 蒙版 + 文字指令） | 局部裁区与去元数据后发送；服务可能重画蒙版外像素，本机只用已确认的目标/软边/保护覆盖融合 |
| 局部替换 | 同上，另带描述 | 与消除共用补片模型，保留操作类型；蒙版为引导，采用前按本机覆盖核对 |
| 生成背景 | OpenAI `images/generations`（只发文字与必要规格） | 主体蒙版与合成都留在本机；候选作为受管背景层插入或替换，保留主体原色 |
| 生成式扩图 | 本机按原画幅与四侧增量铺好新画布，用 `images/edits` 与蒙版标记新增区域并附边缘上下文 | 原画幅只在新增区域与用户明确允许的内侧接缝参与融合；上下文尺寸受服务单次请求上限约束时先提示实际范围并重新确认 |

**桌面授权方式。** 用户在「偏好 → 生成式处理」录入自己的 OpenAI API 密钥（在 OpenAI 控制台创建，按量计费到用户自己的账户）。密钥由 macOS 钥匙串保存（服务 `com.lumicraft.generative.openai`，账户 `api-key`），只在向 `api.openai.com` 发请求时使用；不随安装包分发，不进日志、遥测或诊断；启动和打开照片不验证凭据也不连接服务。用户可在偏好中更新、移除密钥或停用服务；停用、改凭据或移除会使未提交的发送确认失效。

**费用口径。** 确认页显示费率与本次估算区间/上限，计费主体为用户的 OpenAI 账户；明确提示已被服务处理的失败请求可能计费。模型默认 `gpt-image-2.5-sunburst`（编辑精度优先；与 Flare 同费率）。

**来源标记。** 把返回图像转成线性工作像素后重新编码会保留 OpenAI 在返回像素中的可见内容，但无法保留其 C2PA 签名容器；本机在生成对象记录中保存服务、模型、请求标识与来源标记说明，界面与成片说明中如实写明经由 OpenAI 生成。

## 待解决

- 四项操作的真实画质、蒙版响应与扩图接缝尚未用真实凭据在可授权样片上核对；正式发布前按任务 3.4 用真实回执走查，未通过的操作保持不可用并单列原因。
- Apple Image Playground 在本机不可用（`notSupported`），无法评估其分辨率、摄影质感与离线条件；不进入首版。
- FLUX API 因输入/输出可被服务方用于训练与二次使用，不接入首版；保留为后续调研对象。
- 无可用外部服务时，常规取样修复、本机换底、裁剪与离线交付照常使用，生成入口只说明原因。

## 实测与核对记录

- 2026-12-22 · 本机 `swiftc` 探针调用 `ImagePlaygroundViewController.isAvailable` 得 `false`，`ImageCreator()` 20 秒内返回 `notSupported`。
- 2026-12-22 · OpenAI 与 FLUX 的接口、价格、条款与来源标记信息来自上述公开文档；未发送照片，未进行真实 API 调用。
