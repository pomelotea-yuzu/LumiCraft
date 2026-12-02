# 已定决策

只记录结论与依据，不记录讨论过程。被替代的条目保留并标注替代者。

## D1 · 项目名 LumiCraft（2026-11-29）

lumi + craft。目录 `~/Developer/project/LumiCraft`，crate 前缀 `lumicraft-`，MCP server 标识 `lumicraft`，bundle id `com.lumicraft.app`。crates.io 上 `lumicraft`、`lumicraft-core`、`lumicraft-gpu` 均可用。

## D2 · 引擎以 op 列表为核心（2026-11-29）

效果只把参数翻译成 `Op` 列表，预览与导出跑同一份 op；CPU 与 GPU 后端实现同一套 op。依据：只有共用同一份渲染描述，才能保证预览与导出一致、后端可替换。

## D3 · 参数规范（2026-11-29）

`domain.key` 为稳定标识，发布后不改名；类型、范围、默认值集中定义；GUI 控件与 MCP JSON Schema 从同一份 `ParamSpec` 生成。依据：参数需要同时驱动界面、预设与自动化接口，集中定义可避免语义漂移。

## D4 · 磨皮四套全部实现，目标追平或超越（2026-11-29）

质感、高低频、水润、Hessian 斑点四套进入 P0；以"合成图 + 真实图"双对照收敛参数与顺序。依据：用户决策。

## D5 · 祛瑕疵先传统算法（2026-11-29）

P0 用斑点检测 + 修补；AI mask 作为 P1 增强，通过 `MaskProvider` 接口接入。依据：用户决策；AI 仅作为 mask 提供者，避免端到端黑盒。

## D6 · 导出格式含 PNG（2026-11-29）

JPEG / PNG / WebP / TIFF；批量导出走独立队列与内存预算。依据：用户决策。

## D7 · GUI 与 MCP 共用引擎（2026-11-29）

Tauri command 与 MCP 工具同名同参（`params.set`、`export.start` 等），业务全部在 `lumicraft-core`；耗时操作返回 `task_id`。依据：工具在本地执行、GUI 与自动化共用同一服务层，可避免两套语义。

## D8 · 模型按哈希寻址且不入库（2026-11-29）

模型清单记录 `hash + version + path + 输入规格`，权重不提交到仓库；只使用可授权模型。依据：内容寻址便于模型替换与完整性校验。

## D9 · 不引入第三方产品的代码、模型与素材（2026-11-29）

本仓库只包含自研实现；不复制任何第三方产品的代码、模型权重、素材与文案。

## D10 · 仓库流程参照 dsh-cona（2026-11-29）

采用 AGENTS.md 接手索引、`openspec` 规格与 change 归档、双审流程、门禁脚本、双语固定文档。依据：用户指定参照 `../dsh-cona`。

## D11 · 自定义预设纳入首发门槛（2026-11-30）

首发支持保存和重复应用自己的全局调整，减少跨批次重复调色；内置风格库不是首发门槛。依据：用户确认。建议范围与验收见[首发能力与验收 L10](../product/2026-11-30-launch-scope-and-acceptance.md#2-首发能力与验收)。

## D12 · 基础锐化与降噪纳入首发门槛（2026-11-30）

首发提供独立的全图锐化与降噪强度滑块，AI 降噪不作为首发门槛。依据：用户确认。范围与验收见[首发能力与验收 L11](../product/2026-11-30-launch-scope-and-acceptance.md#2-首发能力与验收)。

## D13 · 首发各桌面平台均支持 RAW（2026-11-30）

**已被 D14 替代。** 以下为调整前的范围。

RAW 不是单一系统专属能力；全桌面平台目标按 macOS、Windows、Linux 规划，并使用同一份经过验证的 RAW 支持清单。具体系统版本、架构、相机型号和 RAW 录制模式按样片验收，不承诺所有机型。依据：用户确认跨平台方向。

## D14 · macOS 优先首发并支持 RAW（2026-11-30）

替代 D13 的首发平台范围。首发只验收 macOS，RAW 仍是首发门槛；Windows 和 Linux 留待后续评估。具体 macOS 版本、芯片架构和 RAW 支持清单由实测确定。依据：用户确认先做 Mac。当前其他平台是否立项见 D16。见[RAW 样片与 macOS 验收](../product/2026-11-30-launch-scope-and-acceptance.md#4-raw-样片与-macos-验收)。

## D15 · 常规精修纳入首发门槛（2026-11-30）

首发在同一工作区交付构图（裁剪、旋转、拉水平）、曲线与 HSL、画笔与渐变局部调整、基础修补。镜头与透视校正、主体与天空自动选择、进阶人像工具保留在总体路线，不以这些能力齐备作为首发前提。依据：用户确认常规精修的首发边界。见[首发能力与验收 L03–L06](../product/2026-11-30-launch-scope-and-acceptance.md#2-首发能力与验收)。

## D16 · 当前只做 macOS，其他平台按用户需求启动（2026-12-01）

细化 D14，不改变 macOS 首发的 RAW 门槛。当前开发、试验、验收和交付只面向 macOS；不安排 Windows、Linux 或移动端的适配、复测或支持承诺。有明确用户需求时再评估目标平台与范围，不因框架具备多端能力而提前开展。依据：用户确认。

## D17 · 首发定位为轻量修图软件（2026-12-01）

首发完整交付「打开就能修完一张」和「修完并交付一组」两条任务，不以替代完整专业摄影套件为目标。轻量同时指运行开销、操作成本和外部依赖；不牺牲原片保护、编辑恢复和成片一致性。首发不建设完整图库、项目管理、账号与云同步或插件系统；AI 不作为首发门槛。不改变 D14–D16 和已确认的首发能力。依据：用户确认的首发方向。范围与取舍见[首发能力与验收](../product/2026-11-30-launch-scope-and-acceptance.md)。

## D18 · C03 的 RAW 显影后端用 Rust 绑定 Apple 框架（2026-12-02）

首版 RAW 显影走 `objc2-core-image` 从 Rust 调 `CIRAWFilter`，并在 `lumicraft-io` 内部定义 `RawDeveloper` 接口：只有该接口的实现依赖 Apple 框架，`lumicraft-core` 与 Tauri 不实现显影，非 macOS 平台不加载 Apple 模块。不采用构建期 Swift／ObjC 桥（第二条工具链与 C ABI 接缝无收益）；不采用 `rawler`：其 0.8.0 上游 manifest 标注 `LGPL-2.1`，与 D9 的许可红线冲突。平台绑定来自 `CIRAWFilter` 本身而非调用语言，与 D16 的 macOS 首发范围一致；将来其他平台需要的是接入并重新验收新的显影后端，不是重做成像链。依据：用户确认选 B。见 [C03 RAW 后端选型](../../openspec/changes/archive/2026-12-02-establish-macos-image-pipeline/implementation/08-raw-backend-recommendation.md)。
