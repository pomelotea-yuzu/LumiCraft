# LumiCraft · 接手索引（AGENTS.md）

> 默认中文。已定方向与边界查 `docs/knowledge/decisions.md`；设计草案里的建议不等于已定决定。

## 一句话

LumiCraft 是 macOS 首发的 Rust + Tauri 修图应用：保存每张照片的非破坏编辑，预览与导出共用成像计划。多后端、GUI／MCP／CLI 共用引擎是演进方向，不是首发前置。

## V2 本机自用交付底线

**V2 只在本人 Mac 上自用**（[D24](docs/knowledge/decisions.md#d24--v2-只做本机自用收尾2026-12-14)）。已定功能、必做架构与原片／编辑安全在同一个本地 Release App 实现并验收；不把实验开关、功能缺项、未测冒充完成。不安排公发安装包、其他机型、签名公证或独立新手验证。

- 规划和审阅 Change 时，给必做能力明确责任和可复核证据。实际功能、架构或安全缺项交责任 Change／FIX；C24 只做本机收尾，不补做功能，不重复全部历史验收。范围不清先确认，不擅自删功能，也不把公开分发条件重新加作前置。

## 当前入口

按任务取读，不必通读所有历史交接。

- **首版范围与架构**：[V2 首版架构与功能定稿](docs/architecture/macos-v2-architecture-and-features.md)。十个模块、必做架构与本机收尾以此为准；带日期的 V1／V2 设计和讨论稿是背景，不另定首版范围。
- **实施顺序与验收归属**：[V2 Change 清单](docs/engineering/2026-12-06-macos-v2-change-plan.md)。C13–C33 不按编号开工；C30–C32 承接必做架构，C33 补首版默认 Metal 散景（不重开 C21），C23 先采基线再收口真实负载，C24 最后做本机自用验收。
- **当前活动与实际状态**：[OpenSpec 变更索引](openspec/changes/README.md)。C25（扩展读片兼容）、C26（每图多方案）、C30（共享配方与两层计划）、C14（单人人物选择与确认分析闭环）与 C31（按依赖重算与分块执行）已完成并归档：C14 交付真实离线单人选区、确认蒙版续修与恢复、与 LUT 同票冻结及 Q-010 应用图标；同包真 GUI 33/33。C31 完成正式 CPU 路径依赖复用/准确块执行、分配前计费与最后持有者退租；T01–T16 全部完成，T14 真 GUI 由 t14/t14b/t14c 合计覆盖，T08 未应答帧进程级三腿 23/23，门禁全绿。FIX06（C31 后编辑质量复验与定向修复）亦已归档：请求级预览定时器窄修关闭 Q-012，真 RAW 画笔跨块像素零差关闭 Q-005，构图／曲线／混色真实手势补齐关闭 Q-003；RAW 曝光预算拒绝记性能分流交 C23，出片失败 GUI 腿交 C24-03，Q-013 交独立构图 FIX，均不改判。C32（三类任务统一准入与生命周期）已归档：三类共享有界准入与任务账本、发布交界只读核对；正式 `.app`（`83631f3`）两轮真机 28/28 + 18/18，三类准入、成片读回、发布核对与同身份等待链（`LUMICRAFT_C32_TRACE=1` 受控取证）均有证据，T01–T16 完成、门禁全绿，不代签 C23/C24。C16（人像几何与液化）已归档：Q-018 锚半径缺陷修复并 r11 同包真机复验，五官/腰身/手推分项、冷开出片、分析与取样五组判据达标，T01–T16 完成、门禁全绿；C16-02 投影量化差与真机交叉手势按交付方决定以分层证据判定，边界见其 HANDOFF，不代签 C23/C24。C17（本地美妆）已归档：唇色／腮红两项内建色、可见部位定位与硬排除、确认事务与冷开续修、共享配方/块键、三条出片分支冻结与单右栏均已接通；T01–T13 完成、门禁全绿，Release 同包真样片出片与中性对照 maxdiff 70、≥2 码值像素 5414。真 GUI 完成人物确认→美妆识别/确认→滑杆草稿，导出按钮自动化未触发，已由 Release 服务同包出片补齐，边界见其 HANDOFF，不代签 C23/C24。C18（主体与天空蒙版）已归档：两套独立离线入口、确认事务与恢复、块键与出片冻结已过服务级四判据，真供应者与候选包 GUI 冒烟 9/10；反选 GUI 与完整 A/B/冷开/PNG 主链未测，边界见[交接](openspec/changes/archive/2026-12-12-deliver-subject-and-sky-masks/HANDOFF.md)，不代签 C23/C24。C19（背景、图层与模板）已归档：有版本合成栈、O 网格主体裁切与有序合成、可撤销图层编辑与「照片卡片」模板、冷开恢复和三入口出票冻结（修复 C19-R01 的 auto/composition 移交）；新建 photo-compositing 规范并并入另两份主 spec。Core／服务／控制器确定性夹具（7+3+14 项）与全门禁通过、Release 构建通过；真 GUI 主链与完整预算矩阵按边界记为 blocked/untested，见[交接](openspec/changes/archive/2026-12-12-deliver-background-layers-and-templates/HANDOFF.md)，不代签 C23/C24。C20（胶片质感、颗粒与辉光）已归档：三项独立开关／强度／复位、草稿确认撤销链、类型化预设与按项同步、完整 O 格正式分派及坏档出票拒绝；新建 film-style 规范并并入 macos-image-pipeline 与 sync-and-presets。全门禁绿（195 node tests）、定向 Rust 8/8、服务级整链 2/2、core film 12/12；**真 GUI 主链 10/10**（坐标驱动三项开关/滑块/复位→冷开→当前 1 张 PNG 原尺寸出片独立读回，见 `artifacts/c20-verification/gui_main_chain.json`）。GUI 交互另修三个前端 stale 基线/竞态 bug（含回归测试）。真 RAW／所选 GUI 整串、完整预算矩阵及退役重试未取全证据（untested），见[交接](openspec/changes/archive/2026-12-12-deliver-film-texture-grain-and-glow/implementation/README.md)，不代签 C22/C23/C24。C21（深度与镜头虚化）已归档：新建 lens-blur 规范并并入另三份主 spec；离线 Small 深度（Apache-2.0）经 Apple Core ML 派生包随包，候选检查/点焦确认/强度草稿/撤销冷开、P 格散景核与遮挡、预览与出票冻结重取全部接通。T01–T13 完成、全门禁绿（200 node tests）；包内真实模型跑通 A 三层 0.359>0.017>0.004 与 B 发丝 0.196>0.000，分带重拼/Region/两档预算对照通过，出片端到端冷开逐通道零差；整链抓修六处真 bug（canonical_parts 漏段、栅格坐标语义、快照层漏字段、分带绕过 lens、单票附件未绑定、模型未随包）。External 默认额度按用户授权由 64MiB 提到 256MiB。真 GUI 点焦主链 pass（`c07ad80` 修复包：估计→改点→应用→冷开→强度→当前 1 张 PNG 原尺寸出片独立读回；主链修出预览票缺绑定、冷开面板不刷新、确认回执缺文档、铺边深度整格归一化、散景热循环五处真缺陷；A 24MP 散景出片约 6 分钟属性能观察，C33 实现 Metal 加速、C23 整机验收），块级 halo 复用计数 untested，见[交接](openspec/changes/archive/2026-12-12-deliver-depth-and-lens-blur/implementation/README.md)，不代签 C23/C24。当前状态：C23 已于 2026-12-14 按用户决定**接受现状并归档**（「未通过即归档」，归档不等于判据通过）——C33 逐帧回执开销在本 change 内修复（`5d0f138`），最终候选 `adaa8f72…` 全腿复采：**C23-02 的 EV raw-100 维持未通过**（冷机确认轮 229/234/219/215 在锁内、单轮 269>246 尖峰；raw Fit/普通两格与冷开通过），混合 RSS 按 **v1.2 有效轮语义判过**（47.11% 达标轮；66.03% 失败轮与历史轮 54.62% 全登记，65% 线位于平台解码器尾值波动带内）；**C23-03 的 24MP/手势/混合结构判据全部通过**；C33-01／02 签过、**C33-03 已签收**（结构全过，资源分布附边界交 C24 复核）。B11 点调色/全质感组保持阻塞、发布覆盖维持未定（已决）。判据→证据见 [C23 HANDOFF](openspec/changes/archive/2026-12-13-validate-real-workload-performance/HANDOFF.md)、[08](openspec/changes/archive/2026-12-13-validate-real-workload-performance/implementation/08-phase-b.md)、[11](openspec/changes/archive/2026-12-13-validate-real-workload-performance/implementation/11-ev-cold-confirm.md)；C24 放行独立，不代签。[FIX08 · 接通图层合成与本机素材重连](openspec/changes/archive/2026-12-14-connect-composition-and-asset-relink/HANDOFF.md) 已归档（2026-12-14）：C19/C29 图层右栏与本机素材导入/失联重连接进正式生产链，R11 条件写/R12 身份/R13 计费落地，FRAME_VERSION 升 v3 接修边工具帧守卫，修四处主链真 bug；四判据证据冒烟 17/17+失联 18/18+R03 9/9+R01 链路 10/10、门禁 222 node 全绿；R01 四类见证逐帧+零差按 C19 替代路径 blocked，不代签 C24。
- **规则与分流**：[已定决策](docs/knowledge/decisions.md)、[开发流程](docs/development/workflow.md)、[问题与质量台账](docs/engineering/quality-backlog.md)。其他文档从[文档地图](docs/README.md)进入。
- **最近归档**：[C24 · V2 本机自用收尾](openspec/changes/archive/2026-12-14-qualify-macos-v2-release/HANDOFF.md)（2026-12-15 归档，本机自用验收完成）：同一 canonical Release `a87f6f34…`（macOS 27.2.1/arm64 M5 Pro）离线五组本机判据全过——单图 JPEG/HEIC/高位深 TIFF/真显影 NEF（编辑确认→冷开恢复→原尺寸 PNG 独立解码→原片不变）、旧档与备份（读回备份值而非改动值+坏备份不动现用库）、写失败明确反馈、组图接续/同步/指定目标出片、RAW 100% 拖动无阻断+默认 Metal；真 GUI **93/93**、门禁全绿（222 node tests），增量并入 macos-launch-candidate。RSS 腿已由用户本机前台按 C23 v1.2 复核（冻结候选 `adaa8f72…` 一轮 14/14，峰值 2.197 GiB、尾/峰 50.45%≤65%，见 `artifacts/c24-verification/rss-frontstage-recheck.md`，C23 历史轮原样保留）；C23 EV raw-100 `269>246` 维持未通过、B11/C28-01/FIX08 R01 零差按 D4 原样保留，不冒充通过、不产生对外发布结论。上一条为 [FIX08 · 接通图层合成与本机素材重连](openspec/changes/archive/2026-12-14-connect-composition-and-asset-relink/HANDOFF.md)（2026-12-14 归档）：四判据证据冒烟 17/17+失联 18/18+R03 工具帧 9/9+R01 主体裁切链路 10/10，门禁 222 node 全绿，四处主链真 bug 修复；R01 四类见证逐帧+零差按 C19 替代路径 blocked。再上一条为 [C23 · 真实负载性能基线与剩余瓶颈](openspec/changes/archive/2026-12-13-validate-real-workload-performance/HANDOFF.md)（2026-12-14 接受现状归档）：最终候选 `adaa8f72…` 上冷开/24MP/手势/混合结构通过、混合 RSS 按 v1.2 有效轮语义判过；**EV raw-100 未通过**（冷机确认轮单轮尖峰 269>246，用户决定接受，边界交 C24）；C23-01 不签、B11 点调色/全质感组阻塞、发布覆盖未定；归档不等于判据通过，不代签 C24。上一条为 [C33 · 镜头虚化 Metal 加速](openspec/changes/archive/2026-12-13-accelerate-lens-blur-with-metal/HANDOFF.md)：逐帧回执回归在 C23 内修复 `5d0f138`，C33-01／02 签过、C33-03 已签收（结构全过；RSS 按 v1.2 有效轮语义通过、失败轮保留、波动带交 C24 复核）；旧两轮 v1.1 失败保留。上一条为 [C27 · 持久文件夹项目与原片重连](openspec/changes/archive/2026-12-13-deliver-persistent-folder-projects/HANDOFF.md)：定向 7/7、同一 Release 主串 10/10 + 无项目重连短探针 8/8，门禁全绿，不代签 C23/C24。

## 当前实现与历史证据

- 查已实现行为：源码 > `openspec/changes/archive/` > `openspec/specs/` > `docs/` > 本文件。在途 Change 的范围与验收看其提案和增量规范，计划不代表能力已实现或已通过。
- 需要旧实现、验收记录或故障根因时，从 [OpenSpec 变更索引](openspec/changes/README.md#已归档与替代记录)按 Change 查归档，不把历史交接当作常驻必读。V2 从 C01–C12 和 BR01–BR03 继续；**C12 是用户决定未通过即归档的内部候选，不是首版发布证据**，未测／受阻项照实保留。
- 比较成片优先用同构建、同目标参考；跨构建遵循 [C05 浮点口径](openspec/changes/archive/2026-12-03-deliver-basic-adjustments/HANDOFF.md)，不要把已知的 1-LSB 编译差误判为行为回归，也不要据此放宽同构建判据。

## 红线

- 不复制第三方产品的代码、模型权重、素材与文案；只使用自研或明确可授权的内容。
- 参数 `key` 发布后不改名；语义变化走 `engine_version` 迁移。
- 预览与导出必须共用成像配方及算子语义；目标执行计划可以不同，不允许两套成像算法。
- 未测、受阻不得当作通过；不以放宽边界冒充通过。
- 不引入与 MIT 不兼容的依赖；模型必须可授权。
- 未经明确指示不 push、不打 tag、不改全局 git 配置。

## 门禁

`./scripts/check.sh`（`cargo fmt --check`、`clippy -D warnings`、`cargo test`、仓库洁净度）；只查洁净度用 `./scripts/check.sh --hygiene`。

首次克隆后执行：`git config core.hooksPath .githooks`。

## Change 工作流

新能力先在 `openspec/changes/<yyyy-mm-dd>-<english-name>/` 写 `proposal.md`、`design.md`、`tasks.md` 与 `specs/<capability>/spec.md`；写完不立即提交，由非作者 Agent 在 change 内写 `review.md`，作者修订并在 `review-response.md` 记录依据，双审确认后再提交。完成后把增量 spec 并入 `openspec/specs/`，change 移入 `openspec/changes/archive/`。

## 文件落点与清理

运行构建、探针、导出或验收前，先确认输出路径。看[开发目录说明](docs/development/README.md)和[本机产物与证据规则](artifacts/README.md)。

- **`target/` 和其他 Cargo target 目录只放可重建的构建产物。** 不把原片、私有 LUT、验收报告或唯一一份安装包留在那里；要长期复核的包或二进制先另存到 `artifacts/release-evidence/`，登记构建身份并校验摘要。清理前先确认没有构建在跑、需要的证据已保留，优先用限定目录的 `cargo clean`，不手工重排 Cargo 子目录。
- **生成结果写 `artifacts/`，真实输入走 `datasets/`。** 截图、导出的成片、原始日志和生成图放既有验收目录或 `artifacts/<任务>-verification/`、`artifacts/<任务>-fixtures/`；一次性中间件用系统临时目录。不在仓库根建 `out-*`、`tmp-*`，不往 `docs/`、`fixtures/` 或 Change 目录散放运行结果。Change 内只记录结果摘要、判据与证据路径。
- **提交只带源码、文档、配置和用于验证的可复现夹具。** 原片、私有 LUT／辅助素材、模型权重与实机产物不入库，不用 `git add -f` 绕过忽略规则。清理只动已确认可重建或无用的内容；不要批量清空 `artifacts/`、`datasets/` 或用户应用数据，也不要擅移已被验收记录引用的路径。
