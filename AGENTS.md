# LumiCraft · 接手索引（AGENTS.md）

> 默认中文。已定方向与边界查 `docs/knowledge/decisions.md`；设计草案里的建议不等于已定决定。

## 一句话

LumiCraft 是 macOS 首发的 Rust + Tauri 修图应用：保存每张照片的非破坏编辑，预览与导出共用成像计划。多后端、GUI／MCP／CLI 共用引擎是演进方向，不是首发前置。

## 权威性

源码 > `openspec/changes/archive/` > `openspec/specs/` > `docs/` > 本文件。

## 必读

- `docs/knowledge/decisions.md` —— 已定决策与仍有效边界。
- `docs/knowledge/desktop-editing-feasibility.md` —— C02 实测、适用边界和待补验证。
- `docs/architecture/2026-12-01-macos-editor-architecture-v1.md` —— 首版软件架构设计稿，对应产品能力与交付切片。
- `docs/architecture/2026-12-06-macos-editor-architecture-v2.md` —— V2 架构、产品范围及 V1 兼容边界（待审；不改变在途 Change 的范围）。
- `docs/engineering/2026-12-06-macos-v2-change-plan.md` —— 已重写的 V2 候选 C13–C29，含 V1 归档交接、依赖、验收和编号衔接（未立项；C25/C26 前置，C24 最后放行）。
- `docs/product/2026-12-07-v2-module-decisions.md` —— V2 十个模块、首版行为和六项已确认的范围审阅结论。
- `docs/product/2026-11-30-launch-scope-and-acceptance.md` —— 首发范围与 L01–L11 验收。
- `docs/engineering/2026-11-30-macos-launch-roadmap.md` —— 首发 M0–M3；配套 Change 清单定义 C01–C12 能力主线、UI01 起的桌面 UI 副线及 FIX01 起的问题与质量副线。
- `docs/engineering/quality-backlog.md` —— 用户反馈、缺陷及挂账入口；在原 Change 内处理还是单独立项，以这里的分流规则为准。
- `docs/development/workflow.md` —— Change 双审、归档与门禁。
- `openspec/changes/archive/2026-12-02-establish-macos-image-pipeline/HANDOFF.md` —— C03 已归档交接：已核实事实、踩过的坑、RAW 后端定案（D18＝CIRAWFilter）；增量规范并入 `openspec/specs/macos-image-pipeline/spec.md`。
- `openspec/changes/archive/2026-12-02-establish-nondestructive-workspace/HANDOFF.md` —— C04 已归档交接：W01–W07 真 GUI 验收、七处只有真跑才能发现的缺陷、自动化侧的坑；接口与边界（参数、修订、坐标、记录、任务快照）见该目录 `implementation/11-c05-onwards-handoff.md`，规范并入 `openspec/specs/nondestructive-workspace/spec.md`。C05／C06 另见下面两条交接。
- `openspec/changes/archive/2026-12-03-deliver-basic-adjustments/HANDOFF.md` —— C05 已归档交接：十四项基础调整、共享成像计划与三层身份、质感源块、租约记账、导出接纳、重开迁移；证据状态与 untested 清单（B11/B12/L02）见该文件；规范并入 `openspec/specs/basic-adjustments/spec.md`。**注意：跨二进制存在 1-LSB 浮点编译差，像素判据须同上下文自比。**
- `openspec/changes/archive/2026-12-04-deliver-desktop-editor-shell/HANDOFF.md` —— UI01 已归档交接：正式启动与空白态、单行顶栏／大画布／单右栏、同一右栏切工具、保存与导出分别反馈；亮／暗两套外观与零饱和中性灰的呈现规则见该 change 的 `design.md` D2／D6；顺带修复的**适窗 + 邻域算子网格伪影**（clarity ≠ 0）根因与判据见同目录 `implementation/08-handoff-grid-artifact.md` §8。UI 副线后续（UI02／UI03）与 C07／C09 的桌面接入位置从这里接手。
- `openspec/changes/archive/2026-12-05-deliver-style-browser/HANDOFF.md` —— UI02 已归档交接：右栏「调整／风格」切换、真实「我的预设」快捷与超量全览、按名称和 C05 分组找选、共享成像的参考小图有界队列，以及复用 C10 的意图／令牌试用。前端在发请求前推进意图、关闭时无 token 也发绑定原上下文的取消；服务安装候选时同锁复核、应用时冻结提交票据。Release 真 GUI 20/20，交付方 21:43 肉眼签收主路径与布局，规范并入 `openspec/specs/style-browser/`。
- `openspec/changes/archive/2026-12-04-deliver-local-adjustments/HANDOFF.md` —— C07 已归档交接：多选区局部调整（画笔／线性／径向）、schema 3／engine 0.4.0 与旧档迁读、`edit_context` 失效语义、局部白名单与上限。性能卡顿挂账为已知限制；改前端必须 touch 后强制重编译的坑也在这里。
- `openspec/changes/archive/2026-12-05-deliver-repair-and-detail/HANDOFF.md` —— C08 已归档交接：原画布小点修补（稳定 ID、源网格 S 像素中心口径、3…64 半径、每图 32 点、确定性供体选样与羽化合成）、独立锐化／降噪两轴、schema 4／engine 0.5.0 与版本化参数白名单、共享源阶段顺序与执行缓冲预算租约；证据与未测项见该目录 `implementation/verification.md`，规范并入 `openspec/specs/repair-and-detail/spec.md`。
- `openspec/changes/archive/2026-12-04-deliver-composition-and-color-tools/HANDOFF.md` —— C06 已归档交接：S/B/G/O 四层坐标、点曲线与八色域混合、共用的成像计划与反投取样、桌面工具与回执门禁、schema 2 旧档迁读；证据与未测项见 `implementation/verification.md`，规范并入 `openspec/specs/composition-and-color-tools/spec.md` 与 `openspec/specs/nondestructive-workspace/spec.md`。从 C07 起接手坐标与快照契约先看这里。
- `openspec/changes/archive/2026-12-05-deliver-export-workflow/HANDOFF.md` —— C11 已归档交接：同一导出面板与范围接纳、冻结票与只读事务、Full/Fit 共用执行、安全发布与失败项重试；Release 真 GUI 与 RAW 混合组未测项见 `implementation/verification.md`。增量规范并入 `openspec/specs/export-workflow/`。
- `openspec/changes/archive/2026-12-06-isolate-export-execution/HANDOFF.md` —— FIX03 已归档交接（**Q-007 关闭**）：旧单张与 C11 冻结票两条执行链及专用辅助搬到 `crates/lumicraft-service/src/export_exec.rs`；公开 API、接纳调度、输出行为与历史未测状态不变。六格独立读回与有界相位握手有证据，FIX03-01～04 全 `pass`，门禁全绿；仅测试探针不进产品路径。增量规范并入 `openspec/specs/export-workflow/`。
- `openspec/changes/archive/2026-12-06-partition-editor-responsibilities/HANDOFF.md` —— FIX04 已归档交接：页面抽出 `style_controller.js`／`export_controller.js`，Tauri 40 个命令分五组、服务 25 个编排方法分两组、七块尾部测试移入同模块 `tests.rs`；唯一行为变更是迟到的试用开始成功回执不再重新点亮 UI 或清掉新请求的 pending。55 个命令函数体零差异、测试身份 507→508 且 ignored 20/20 不变；正式 Tauri 特性构建 + 隔离数据根真 GUI 6/6，门禁全绿。真实 WebView 回包顺序与原生选址未代签；改风格/导出先读两个控制器，改票语义先跑 `trial_ack.test.js`。增量规范并入 `openspec/specs/desktop-editor-shell/`。
- `openspec/changes/archive/2026-12-05-backfill-editor-polish-and-fit-grid/HANDOFF.md` —— FIX01 已归档交接（问题与质量副线，**事后补录**）：UI01 收尾时直接落地的亮／暗两套外观与控件呈现收口，以及适窗重采样单值散射导致的透明网格修复。独立审阅在实现之后才做，历史门禁、实机与像素专项本次未重跑；证据边界见该目录 `implementation/verification.md`。规范并入 `openspec/specs/desktop-editor-shell/spec.md` 与 `openspec/specs/basic-adjustments/spec.md`。
- `openspec/changes/archive/2026-12-05-deliver-folder-workspace/HANDOFF.md` —— C09 已归档交接：临时组清单与正式解码接纳、activation_id 贯穿手势/导出/预览、`selectedPhotoIds()` 与单张导出边界、有界缩略图与 RAW 占位；真 GUI 13/14，未测项见 verification.md。
- `openspec/changes/archive/2026-12-05-deliver-selective-sync-and-presets/HANDOFF.md` —— C10 已归档交接：按项补丁契约、本机预设 v2、组图同步接纳门与占用、非活动图精确修订落档、试用意图号与令牌消费；桌面共用项选择器与「我的预设」入口。证据与未测项（预设 GUI 已人工实机走通、写屏障并发仍待测）见该目录 `implementation/verification.md`，规范并入 `openspec/specs/sync-and-presets/spec.md`。
- `openspec/changes/archive/2026-12-05-fix-local-preview-lag/HANDOFF.md` —— FIX02 已归档交接：指针反馈与照片预览解耦，覆盖反馈 p95 228/286 ms → 1/1 ms、确认 ≤266 ms。两个易踩坑：WKWebView 的 rAF 跟着慢合成帧走（改用微任务）、CGEvent 时标不是 WebView 收到输入的时刻。规范并入 `openspec/specs/local-adjustments/spec.md`；Q-001 关闭。
- `openspec/changes/archive/2026-12-06-preserve-v1-imaging-plan/HANDOFF.md` —— BR01 已归档交接：`ImagingConfig` 成为目标无关编译与执行分派的唯一来源，三层身份／V1 顺序不变；组合夹具旧编排参考逐样本零差，普通图与真 RAW 跨构建 PNG 读回 RGB 最大差 0。C12 原 DMG 因 Q-006 不能直接出片，用户授权另案修复后用 BR01 前等配置 Release 重建作对照，不冒认原包；规范并入 `openspec/specs/macos-image-pipeline/spec.md`。
- `openspec/changes/archive/2026-12-06-qualify-macos-launch/HANDOFF.md` —— C12 已归档交接（**用户决定未通过即归档**）：正式页改系统数据域、arm64 `.dmg` 候选与构建身份、默认关闭的同钟观测接缝、Full PNG 写盘 ENOSPC 分类修复；候选包与 Release 二进制 AX 冒烟各 8/8。干净离线首装、RAW 闭环、C12-02～05 真机量测与 L02 为 `blocked/untested`，不冻结支持边界、未发布；规范并入 `openspec/specs/macos-launch-candidate/spec.md`。
- `openspec/changes/archive/2026-12-06-bind-and-freeze-external-inputs/HANDOFF.md` —— BR02 已归档交接：外部输入按规范内容／解释／表示分离绑定，限量读取与租约、预览失效交错、C11 接纳冻结、同票在办／终态重试与无引用 V1 兼容；BR02-01～05 全 `pass`，合规门禁全绿。真实格式、导入与 GUI 留给 C13；规范并入 `openspec/specs/external-imaging-inputs/spec.md`。
- `openspec/changes/archive/2026-12-06-align-analysis-results/HANDOFF.md` —— BR03 已归档交接：类型化软蒙版绑定实际输入，在 S 像素中心取权重并接入共享局部阶段；服务按确认账本同锁失效、代次复核、有界租约与迟到回执拦截。BR03-01～04 全 `pass`，门禁全绿。合成供应者只在 `#[cfg(test)]` 接线；真实供应者、持久化与带蒙版出片留给 C14／C18；规范并入 `openspec/specs/analysis-results/spec.md`。

## 红线

- 不复制第三方产品的代码、模型权重、素材与文案；只使用自研或明确可授权的内容。
- 参数 `key` 发布后不改名；语义变化走 `engine_version` 迁移。
- 预览与导出必须跑同一份 op 列表，不允许两套算法。
- 未测、受阻不得当作通过；不以放宽边界冒充通过。
- 不引入与 MIT 不兼容的依赖；模型必须可授权。
- 未经明确指示不 push、不打 tag、不改全局 git 配置。

## 门禁

`./scripts/check.sh`（`cargo fmt --check`、`clippy -D warnings`、`cargo test`、仓库洁净度）；只查洁净度用 `./scripts/check.sh --hygiene`。

首次克隆后执行：`git config core.hooksPath .githooks`。

## Change 工作流

新能力先在 `openspec/changes/<yyyy-mm-dd>-<english-name>/` 写 `proposal.md`、`design.md`、`tasks.md` 与 `specs/<capability>/spec.md`；写完不立即提交，由非作者 Agent 在 change 内写 `review.md`，作者修订并在 `review-response.md` 记录依据，双审确认后再提交。完成后把增量 spec 并入 `openspec/specs/`，change 移入 `openspec/changes/archive/`。

## 文件落点与清理

运行构建、探针、导出或验收前，先确认输出路径；目录分工见 [开发目录说明](docs/development/README.md)。

- **`target/` 和其他 Cargo target 目录只放可重建的构建产物。** 不把原片、私有 LUT、验收报告或唯一一份安装包留在那里；要长期复核的包或二进制先另存到 `artifacts/release-evidence/`，登记构建身份并校验摘要。清理前先确认没有构建在跑、需要的证据已保留，优先用限定目录的 `cargo clean`，不手工重排 Cargo 子目录。
- **生成结果写 `artifacts/`，真实输入走 `datasets/`。** 截图、导出的成片、原始日志和生成图放既有验收目录或 `artifacts/<任务>-verification/`、`artifacts/<任务>-fixtures/`；一次性中间件用系统临时目录。不在仓库根建 `out-*`、`tmp-*`，不往 `docs/`、`fixtures/` 或 Change 目录散放运行结果。Change 内只记录结果摘要、判据与证据路径。
- **提交只带源码、文档、配置和用于验证的可复现夹具。** 原片、私有 LUT／辅助素材、模型权重与实机产物不入库，不用 `git add -f` 绕过忽略规则。清理只动已确认可重建或无用的内容；不要批量清空 `artifacts/`、`datasets/` 或用户应用数据，也不要擅移已被验收记录引用的路径。
