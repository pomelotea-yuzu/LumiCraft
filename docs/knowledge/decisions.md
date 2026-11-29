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
