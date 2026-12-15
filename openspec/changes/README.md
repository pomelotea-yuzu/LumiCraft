# openspec/changes/ · 变更提案

活动 change 放这里。编写、审阅与提交顺序见 [开发流程](../../docs/development/workflow.md)。

## 活动提案

（暂无活动提案。）

## 已归档与替代记录

- [C24 · V2 本机自用收尾](archive/2026-12-14-qualify-macos-v2-release/HANDOFF.md)（已归档，2026-12-15，本机自用验收完成）：同一 canonical Release 二进制 `a87f6f34…`（macOS 27.2.1 / arm64 Apple M5 Pro）离线完成单图（JPEG/HEIC/高位深 TIFF/真显影 NEF）、旧档与备份、失联写失败、组图与性能架构五组本机判据；真 GUI **93/93**、门禁全绿（222 node tests）。增量并入 [macos-launch-candidate](../../specs/macos-launch-candidate/spec.md)。RSS 腿已由用户本机前台按 C23 v1.2 复核：冻结候选 `adaa8f72…` 一轮 14/14（峰值 2.197 GiB、尾/峰 50.45%≤65%），C23 历史轮原样保留，见 [RSS 复核](../../artifacts/c24-verification/rss-frontstage-recheck.md)；C23 EV raw-100 `269>246` 维持未通过、B11/C28-01/FIX08 R01 零差按 D4 原样保留，不冒充通过，不产生对外发布结论。判据→证据见 [implementation/02](archive/2026-12-14-qualify-macos-v2-release/implementation/02-local-selfuse-run.md)。

- [FIX08 · 接通图层合成与本机素材重连](archive/2026-12-14-connect-composition-and-asset-relink/HANDOFF.md)（已归档，2026-12-14）：C19/C29 的正式图层右栏、本机素材导入/失联重连接进生产链；R11 条件写+R12 完整身份+R13 有界计费落地，修模板应用不落档、内置角标身份冲突、首次编辑层表不刷新、cutout wire 往返丢失四处真 bug；FRAME_VERSION bump v3 接修边工具帧守卫（用户授权扩范围）。四判据证据：冒烟 17/17、失联 18/18、R03 9/9、R01 链路 10/10、门禁 222 node 全绿。**R01 四类见证裁片逐帧 + 准确帧/独立 PNG 零差按 C19 替代路径 blocked**（帧探针只抓到相同旧帧），不冒充；不代签 C24。判据→证据见 [implementation](archive/2026-12-14-connect-composition-and-asset-relink/implementation/README.md)。

- [C23 · 真实负载性能基线与剩余瓶颈](archive/2026-12-13-validate-real-workload-performance/HANDOFF.md)（已归档，2026-12-14，用户决定接受现状）：C23-01 维持不签；**C23-02 EV raw-100 未通过**（冷机确认轮 229/269/234/219/215，单轮尖峰超 246；raw Fit/普通两格/冷开通过），混合 RSS 按 v1.2 有效轮语义判过（47.11%；66.03% 失败轮与历史轮 54.62% 全登记）；**C23-03 通过**（24MP Metal/Fit·100%/混合结构）。B11 点调色/全质感组阻塞、发布覆盖未定（已决）；C33-03 签收（附波动带边界）。**归档不等于判据通过，不是发布证据，不代签 C24。** 判据→证据见 [08](archive/2026-12-13-validate-real-workload-performance/implementation/08-phase-b.md)、[11](archive/2026-12-13-validate-real-workload-performance/implementation/11-ev-cold-confirm.md)。

- [C33 · 镜头虚化 Metal 加速](archive/2026-12-13-accelerate-lens-blur-with-metal/HANDOFF.md)（**实施归档，终验交 C23 接续**）：默认随包 Metal、同执行号回执、R03 共享照片放置与 C32 生命周期已取证，T01–T11 完成，增量并入 [macos-image-pipeline](../specs/macos-image-pipeline/spec.md)。旧混合串 62.9%／63.3% 按 v1.1 未过；T12–T14 由 C23 阶段 B 同包计分与门禁回填完成：C33-01／02 签过，C33-03 按 v1.2 有效轮语义签收（47.11% 轮；66.03% 失败轮保留，波动带交 C24 复核），不代签 C24。

- [C29 · 本地备份与恢复](archive/2026-12-13-deliver-local-backup-and-restore/proposal.md)（已归档，2026-12-13）：手动一致快照、校验并显式整库恢复、失败回退与原片／素材失联接续；增量并入 [nondestructive-workspace](../specs/nondestructive-workspace/spec.md)。T01–T13 完成，真 GUI 主串 14/14（同一 Release bin `db2330b8…`）、定向往返 3/3、进程崩溃 4/4、私有层 3/3，全门禁绿；GUI 夹具未造两方案／非中性确认值、失联时预览／出片组合腿与私有层右栏定位入口按边界未签，见[交接](archive/2026-12-13-deliver-local-backup-and-restore/HANDOFF.md)。实现提交 `32614f3`，不代签 C23/C24。

- [C28 · 离线辅助选片](archive/2026-12-13-deliver-offline-culling-suggestions/proposal.md)（已归档，2026-12-13）：按需对当前组图离线只读检查，给出模糊／过曝／相似／单人闭眼四类可忽略建议，走 C32 后台分析、经意图／视图／结果版本仲裁，不写原片／编辑／项目／出片清单。增量并入 [folder-workspace](../specs/folder-workspace/spec.md)。T01–T08、T10–T12 完成，真 GUI 主串 10/10（同一 Release bin `417957e2…`）、闭眼类正式入口真证据；`C28-01` 全类质量未签通过（模糊／过曝／相似缺预标对照，用户决定不补证，`untested`），边界见[交接](archive/2026-12-13-deliver-offline-culling-suggestions/HANDOFF.md)，不代签 C23/C24。

- [C27 · 持久文件夹项目与原片重连](archive/2026-12-13-deliver-persistent-folder-projects/proposal.md)（已归档，2026-12-13）：显式保存具名项目、冷开恢复有序范围/星标/上次位置，目录与单张经内容核验重定位、同名替换不串档；增量并入 [folder-workspace](../specs/folder-workspace/spec.md) 与 [nondestructive-workspace](../specs/nondestructive-workspace/spec.md)。T01–T12 完成，定向 7/7、同一 Release 真 GUI 主串 10/10 + 无项目重连短探针 8/8，全门禁绿；边界见[交接](archive/2026-12-13-deliver-persistent-folder-projects/HANDOFF.md)，不代签 C23/C24。
- [C22 · 手动选片与组图交付入口](archive/2026-12-13-deliver-manual-culling-and-group-delivery/proposal.md)（已归档，2026-12-13）：交付本次星标与网格、不同照片比较、显式导出星标及原生退出守门；增量并入 [folder-workspace](../specs/folder-workspace/spec.md) 与 [export-workflow](../specs/export-workflow/spec.md)。T01–T13 完成，修复版同一 Release 主串 15/15、原生退出 2/2，修复后全门禁通过。证据覆盖边界见[交接](archive/2026-12-13-deliver-manual-culling-and-group-delivery/HANDOFF.md)，不代签 C24。

- [C21 · 深度与镜头虚化](archive/2026-12-12-deliver-depth-and-lens-blur/proposal.md)（已归档，2026-12-12）：离线相对深度驱动的镜头虚化，候选检查/点焦确认/强度草稿/撤销冷开、P 格散景核与遮挡、正式预览与出票冻结重取。T01–T13 完成；新建 [lens-blur](../../specs/lens-blur/spec.md) 并增量并入 [analysis-results](../../specs/analysis-results/spec.md)、[macos-image-pipeline](../../specs/macos-image-pipeline/spec.md) 与 [export-workflow](../../specs/export-workflow/spec.md)。全门禁绿（200 node tests）；包内真实模型跑通 A 三层 0.359>0.017>0.004 与 B 发丝 0.196>0.000，分带重拼/Region/两档预算对照通过，出片端到端冷开零差。整链抓修六处真 bug（canonical_parts 漏段、栅格坐标语义、快照层漏字段、分带绕过 lens、单票附件未绑定、模型未随包）。真 GUI 点焦主链 `pass`（`c07ad80` 修复包：估计→改点→应用→冷开→强度→PNG 出片独立读回；主链修出预览票缺绑定、面板不刷新、确认回执缺文档、铺边深度整格归一化、散景热循环五处缺陷），块级 halo 复用计数 `untested`，见[交接](archive/2026-12-12-deliver-depth-and-lens-blur/implementation/README.md)。不代签 C23/C24。

- [C20 · 胶片质感、颗粒与辉光](archive/2026-12-12-deliver-film-texture-grain-and-glow/proposal.md)（已归档，2026-12-12）：三项可分别开关／调强度的胶片质感、颗粒与辉光，草稿/确认/撤销链、类型化预设与按项同步、完整 O 格正式分派与坏档出票拒绝。新建 [film-style](../specs/film-style/spec.md) 并增量并入 [macos-image-pipeline](../specs/macos-image-pipeline/spec.md) 与 [sync-and-presets](../specs/sync-and-presets/spec.md)。全门禁绿（195 node tests）、C20 定向 Rust 8/8、服务级整链 2/2、core film 12/12、**真 GUI 普通图子链 10/10**（三项开关/滑块/复位→冷开→PNG 出片读回；GUI 交互另修三个前端 stale 基线/竞态 bug）。RAW／所选 GUI 整串、完整预算矩阵及退役重试未取全证据（`untested`），见[交接](archive/2026-12-12-deliver-film-texture-grain-and-glow/implementation/README.md)。不代签 C22/C23/C24。

- [C19 · 背景、图层与模板](archive/2026-12-12-deliver-background-layers-and-templates/proposal.md)（已归档，2026-12-12）：有版本合成栈、O 网格主体裁切与有序合成、可撤销图层编辑与「照片卡片」模板、冷开恢复与三入口出票冻结；新建 [photo-compositing](../../specs/photo-compositing/spec.md) 并增量并入 [external-imaging-inputs](../../specs/external-imaging-inputs/spec.md) 与 [macos-image-pipeline](../../specs/macos-image-pipeline/spec.md)。Core／服务／控制器的确定性夹具与全门禁通过，Release 构建通过；真 GUI 主链与完整预算矩阵按边界记为 `blocked/untested`，见[交接](archive/2026-12-12-deliver-background-layers-and-templates/HANDOFF.md)。不代签 C23／C24。

- [C18 · 主体与天空蒙版](archive/2026-12-12-deliver-subject-and-sky-masks/proposal.md)（已归档，2026-12-12）：主体／天空两套独立离线入口、反选与修边、方案恢复和正式冻结；T01–T13 完成，服务级四判据与真供应者定向测试通过，全门禁绿。候选包带随包模型，真 GUI 冒烟 9/10（主体／天空候选可见并应用；反选 GUI 与完整 A/B/冷开/PNG 主链未测，按边界记录）。增量规范并入 [analysis-results](../../specs/analysis-results/spec.md)、[local-adjustments](../../specs/local-adjustments/spec.md) 与 [export-workflow](../../specs/export-workflow/spec.md)。[交接](archive/2026-12-12-deliver-subject-and-sky-masks/HANDOFF.md)。不代签 C23／C24。

- [源码模块边界整理](archive/2026-12-11-refine-source-module-boundaries/proposal.md)（已归档，2026-12-11）：26 个千行候选逐项拆/留，桌面、服务、Core/I/O 与测试工具分批收口；T01–T06 完成，SC-01～04 有证据，最终门禁全绿，Release 真 GUI 16/16、两份成片跨构建独立读回逐通道零差且哈希一致；增量规范并入 [desktop-editor-shell](../../specs/desktop-editor-shell/spec.md)。[交接](archive/2026-12-11-refine-source-module-boundaries/HANDOFF.md)。首次全门禁有一次并行 LUT 测试波动，单独与全量重跑通过，已如实记录；不代签 C23/C24。

- [C17 · 本地美妆](archive/2026-12-11-deliver-local-portrait-makeup/proposal.md)（已归档，2026-12-11）：单人唇色与腮红、已确认范围内的可见部位定位、内建色限域上色、单项复位与冷开续修、三条出片接纳分支冻结。T01–T13 完成，四判据与全门禁绿；Release 同包真样片确认/出片 maxdiff 70、≥2 码值像素 5414，见[交接](archive/2026-12-11-deliver-local-portrait-makeup/HANDOFF.md)与[证据](../../artifacts/c17-verification/probe/T01-conclusion.md)。增量并入新建 [portrait-makeup](../../specs/portrait-makeup/spec.md) 与另三份主 spec；真 GUI 导出按钮自动化未触发，已由 Release 服务同包出片补齐，不代签 C23／C24。

- [UI03 · V2 组图与交付交互收口](archive/2026-12-11-refine-group-delivery-ui/proposal.md)（已归档，2026-12-11）：同组勾选与键盘、同步方案确认、导出选址及原批结果收口。T01–T12 完成，UI03-01～04 由 960×640 Release 真 GUI 串测 16/16 与定向自动化通过，全门禁绿；[实施摘要](archive/2026-12-11-refine-group-delivery-ui/implementation/01-judgement-summary.md)与[证据](../../artifacts/ui03-verification/README.md)。增量规范并入 [folder-workspace](../../specs/folder-workspace/spec.md)、[sync-and-presets](../../specs/sync-and-presets/spec.md) 与 [export-workflow](../../specs/export-workflow/spec.md)。不接管 C22 新功能或 C23／C24 验收。

- [C16 · 人像几何与液化](archive/2026-12-10-deliver-portrait-geometry-and-liquify/proposal.md)（已归档，2026-12-11）：Q-018 修复并 r11 同包真机复验（鼻宽 +60 眼中心 0.0/0.0px、鼻侧目标点仍 12.06px 变化）；五官/腰身逐项正负归零、背景线 0.0px、独立手推、冷开续修、同修订原尺寸 PNG maxdiff=0、C16-05 读/求值计数与框外半透明见证齐备。T01–T16 完成、全门禁绿（152 node tests）。C16-02 工具投影 GUI 量化差 0.591px 与真机细转第二笔交叉手势按交付方决定以分层证据判定达标，如实保留边界见[交接](archive/2026-12-10-deliver-portrait-geometry-and-liquify/HANDOFF.md)。增量并入 [portrait-geometry-and-liquify](../../specs/portrait-geometry-and-liquify/spec.md)（新建）与另三份主 spec；不代签 C23／C24。

- [UI04 · 编辑工作台交互收口](archive/2026-12-10-refine-editor-workbench-interactions/proposal.md)（已归档，2026-12-10）：单右栏只呈现当前工具，当前照片可就地重试原失败确认。T01～T10 完成，四条判据与门禁全绿；[同包验收](archive/2026-12-10-refine-editor-workbench-interactions/implementation/README.md)核实真实键盘重试、原修订落盘与冷开，不改存档及导出语义、不代签 C23／C24。

- [FIX07 · 编辑质量挂账集中收口](archive/2026-12-10-close-editor-quality-gaps/HANDOFF.md)（已归档，2026-12-10）：Q-013 既有裁框交互、Q-016 帽沿误检、Q-017 人像 100% 手势与同票成片补验关闭；Q-004 蓝域饱和度 37 与保存失败后冷开通过，发布失败及原票恢复仍归 C24-03。四条具名判据及门禁全绿，[最终候选与证据](archive/2026-12-10-close-editor-quality-gaps/implementation/final-verification.md)。

- [C15 · 肤质与祛瑕](archive/2026-12-10-deliver-portrait-skin-refinement/proposal.md)（已归档，2026-12-10）：离线皮肤覆盖、保纹理柔肤、肤色与点祛瑕；归档保留的 Q-016／Q-017 由 FIX07 关闭。整机性能边界见 [C15 实施记录](archive/2026-12-10-deliver-portrait-skin-refinement/implementation/README.md)，不代签 C23／C24。

- [C32 · 三类任务统一准入与生命周期](archive/2026-12-10-coordinate-editor-task-lifecycles/HANDOFF.md)（已归档，2026-12-10）：交互、正式出片和分析共享有界准入与任务账本，补发布交界的本机只读核对；T01–T16 全部完成，门禁全绿。正式 `.app`（`83631f3`）两轮真机 28/28 + 18/18，三类准入、成片读回、发布核对与同身份等待链均有证据；C32-01 等待链按 T01 口径在同一进程／同一账本用真实 `admit_task` 受控取证。增量规范并入 [macos-image-pipeline](../specs/macos-image-pipeline/spec.md) 与 [export-workflow](../specs/export-workflow/spec.md)。不代签 C23/C24。

- [FIX06 · C31 后编辑质量复验与定向修复](archive/2026-12-09-fix-editor-quality-after-tiled-rendering/HANDOFF.md)（已归档，2026-12-09）：窄修请求级预览定时器误隔离（Q-012 关闭）；真 RAW 画笔跨块独立读回零差（Q-005 关闭）、构图／曲线／混色真实手势补齐（Q-003 关闭）。RAW 曝光预算拒绝按规范记性能分流交 C23，出货发布失败 GUI 腿与既有裁框交互分别交 C24／Q-013；门禁全绿，增量规范并入四条主 specs。不代签 C23/C32/C24。

- [C31 · 按依赖重算与分块执行](archive/2026-12-09-execute-incremental-tiled-rendering/HANDOFF.md)（已归档，2026-12-09）：正式 CPU 路径按真实依赖复用与失效、准确目标块执行、块内减少中间量、分配前计费与最后持有者退租；T01–T16 全部完成，C31-01～04 有逐项证据。T14 真 GUI 由 t14 10/10 + t14b 11/11 + t14c 19/19 合起来覆盖；T08 未应答帧进程级三腿 23/23；门禁全绿。增量规范并入 [macos-image-pipeline](../specs/macos-image-pipeline/spec.md)。不代签 C23/C32/C24。

- [C14 · 本地人物选择与确认分析闭环](archive/2026-12-08-deliver-local-person-selection/HANDOFF.md)（已归档，2026-12-09）：真实离线单人选区、确认蒙版续修与恢复、与 LUT 同票冻结；Q-010 应用图标同包解决。C14-01～05 有同包真 GUI 33/33 与门禁全绿证据，不代签 C24。增量规范并入 [analysis-results](../specs/analysis-results/spec.md)、[local-adjustments](../specs/local-adjustments/spec.md)、[export-workflow](../specs/export-workflow/spec.md) 与 [desktop-editor-shell](../specs/desktop-editor-shell/spec.md)。

- [C13 · 本地效果配方与 LUT](archive/2026-12-08-deliver-local-lut-style/HANDOFF.md)（已归档，2026-12-08）：真实 `.cube`、方案试用与保存、等价重绑、冻结出片及按项预设／同步；C13-01～05 的结果和支持边界见交接，不代签 C24。

- [share-image-recipe-and-execution-plans](archive/2026-12-08-share-image-recipe-and-execution-plans/HANDOFF.md)（已归档，2026-12-08）：C30 共享成像配方与两层计划。目标无关 `ImageRecipe` 与两层 `RenderPlan`、算子契约、类型化复合接缝、单张／批项／预览／并排比较的正式入口与二进制比较帧已交付；全量门禁全绿，T12 正式 Release 真 GUI 主路径通过（旧效果跨构建 RGB 最大差 0、并排 22,258 差异像素、B 独立出片哈希不同）。试用归因由 T11 有界屏障自动化覆盖。增量规范并入 [macos-image-pipeline](../specs/macos-image-pipeline/spec.md) 与 [export-workflow](../specs/export-workflow/spec.md)。

- [fix-batch-export-confirmation](archive/2026-12-08-fix-batch-export-confirmation/HANDOFF.md)（已归档，2026-12-08）：FIX05 修复所选／整组出片的逐图确认。旧端 `eddab65` 定向复现确认 A 后切 B 会按 B 出片；修后独立清单、严格冻结与原子接纳生效，提交前错配逐项拒绝、冻结后修改不改原票。5 条服务定向测试、JS 15/15、真 GUI 16/16、门禁全绿。增量规范并入 [export-workflow](../specs/export-workflow/spec.md)。

- [deliver-photo-edit-variants](archive/2026-12-08-deliver-photo-edit-variants/HANDOFF.md)（已归档，2026-12-08）：C26 每图多方案与同图比较。v3 存档备份迁移、方案独立编辑／重开、确认清单同步与出片、并排 100% 与续修全部交付；T01 旧构建 16/16、T15 正式 Release 真 GUI 33/33，跨构建旧效果同目标 RGB 最大差 0，门禁全绿。增量规范并入 [photo-edit-variants](../specs/photo-edit-variants/spec.md) 与 [export-workflow](../specs/export-workflow/spec.md)。
- [expand-macos-input-compatibility](archive/2026-12-07-expand-macos-input-compatibility/HANDOFF.md)（已归档，2026-12-07）：C25 扩展读片兼容。静态 HEIC 与星空堆栈 TIFF 从内容分流到正式工作图、三个原生入口和全尺寸成片闭环；一张既有 NEF 只做回归。T01–T10 全部完成，真 GUI 38/38，门禁全绿；单图导出 0 张缺陷在本次修复。增量规范并入 [macos-image-pipeline](../specs/macos-image-pipeline/spec.md)，并顺带修正 BR01 标题层级。
- [partition-editor-responsibilities](archive/2026-12-06-partition-editor-responsibilities/HANDOFF.md)（已归档，2026-12-06）：问题与质量副线 · FIX04 整理页面控制器、Tauri 命令、服务编排与七块内联测试，并窄修迟到的试用开始回执归属。55 个命令函数体零差异、25 个编排方法体原样迁移、测试身份 507→508 且 ignored 20/20 不变；正式特性构建下隔离数据根真 GUI 6/6，门禁全绿。FIX04-01～05 全 `pass`；真实 WebView 回包顺序、原生选址与混合组出片仍不代签。增量规范并入 [desktop-editor-shell](../specs/desktop-editor-shell/spec.md)。

- [isolate-export-execution](archive/2026-12-06-isolate-export-execution/HANDOFF.md)（已归档，2026-12-06）：FIX03 拆分服务层出片执行，Q-007 关闭。旧单张与 C11 冻结票两条执行链及专用辅助搬到 `export_exec.rs`，公开 API、接纳调度、输出行为与历史未测状态不变；六格独立读回与有界相位握手均有证据，FIX03-01～04 全 `pass`，门禁全绿。增量规范并入 [export-workflow](../specs/export-workflow/spec.md)。

- [align-analysis-results](archive/2026-12-06-align-analysis-results/HANDOFF.md)（已归档，2026-12-06）：BR03 对齐分析结果坐标与失效。类型化软蒙版绑定实际输入，在 S 像素中心取权重并接入共享局部阶段；服务按确认账本同锁失效、代次复核与有界租约仲裁。BR03-01～04 全部 `pass`，门禁全绿；真实供应者、持久化与带蒙版出片留给 C14／C18。增量规范并入 [analysis-results](../specs/analysis-results/spec.md)。

- [bind-and-freeze-external-inputs](archive/2026-12-06-bind-and-freeze-external-inputs/HANDOFF.md)（已归档，2026-12-06）：BR02 精确绑定外部资源并冻结出片输入。以自研合成样点表验证规范内容／解释／表示分离、限量读取与租约、预览失效交错、C11 接纳冻结、同票在办／终态重试和无引用 V1 兼容；BR02-01～05 全部 `pass`，门禁全绿。真实格式、导入与 GUI 留给 C13。增量规范并入 [external-imaging-inputs](../specs/external-imaging-inputs/spec.md)。

- [preserve-v1-imaging-plan](archive/2026-12-06-preserve-v1-imaging-plan/HANDOFF.md)（已归档，2026-12-06）：BR01 保护 V1 编辑与共享成像计划。目标无关的 `ImagingConfig` 成为执行侧唯一来源，三层身份与 V1 语义不变；组合夹具旧编排参考逐样本零差，普通图与真 RAW 跨构建 PNG 独立读回 RGB 最大差 0。C12 原 DMG 因 Q-006 不能直接出片，已单独修复并用 BR01 前等配置 Release 重建作对照，不冒认原包。增量规范并入 [macos-image-pipeline](../specs/macos-image-pipeline/spec.md)。

- [qualify-macos-launch](archive/2026-12-06-qualify-macos-launch/HANDOFF.md)（已归档，2026-12-06，用户决定未通过即归档）：M3 · C12 内部 macOS 发布候选。正式页改系统数据域、候选 `.dmg` 与构建身份、同钟观测接缝、PNG 写盘分类修复已交付；候选包与 Release 二进制 AX 冒烟各 8/8。干净离线首装、RAW 闭环、C12-02～05 真机量测与 L02 为 `blocked/untested`，**不冻结支持边界、不发布、不因归档改判**。增量规范并入 [macos-launch-candidate](../specs/macos-launch-candidate/spec.md)。

- [deliver-export-workflow](archive/2026-12-05-deliver-export-workflow/HANDOFF.md)（已归档，2026-12-06）：M2 · C11 单张与批量导出。同一面板确认当前／所选／整组，冻结每图确认快照与源票，Full/Fit 共用成像执行，安全串行发布与针对性重试；9 条服务集成测试与 4 条 UI 单测通过，门禁全绿。Release 真 GUI 20 张混合组与 RAW 读回等为 `untested`，不因归档改判。增量规范并入 [export-workflow](../specs/export-workflow/spec.md)。

- [deliver-style-browser](archive/2026-12-05-deliver-style-browser/HANDOFF.md)（已归档，2026-12-05）：桌面 UI 副线 · UI02 风格面板与扩展浏览。右栏模式切换、真实预设快捷与超 6 项全览、按名称／C05 分组找选、共享成像的参考小图有界队列；快捷与全览共用 C10 试用，意图前置与无 token 取消、服务候选二次复核、应用票据冻结由服务屏障测试覆盖。门禁全绿，Release 真 GUI 20/20；交付方 21:43 肉眼签收主路径与布局，窄窗视觉／焦点挂账关闭。增量规范并入 [style-browser](../specs/style-browser/spec.md)。

- [deliver-selective-sync-and-presets](archive/2026-12-05-deliver-selective-sync-and-presets/HANDOFF.md)（已归档，2026-12-05）：M2 · C10 按项同步与自定义预设。共享 C05 补丁契约、预设表 v1→v2 事务迁移、组图接纳门与逐图精确修订落档、试用意图号与令牌消费；真 GUI 同步范围与对话框通过，预设 GUI 链路经交付方人工实机走通；写屏障并发窗口仍为 `untested`。增量规范并入 [sync-and-presets](../specs/sync-and-presets/spec.md)。

- [deliver-folder-workspace](archive/2026-12-05-deliver-folder-workspace/HANDOFF.md)（已归档，2026-12-05）：M2 · C09 文件夹工作区。临时组清单、正式解码接纳、激活代次隔离、照片栏/网格/勾选与有界缩略图；C09-01～05 自动化与真 GUI 13/14 有证据，门禁全绿。`restart-single` 与原生面板多文件选择为 `untested`，不因归档改判。增量规范并入 [folder-workspace](../specs/folder-workspace/spec.md)。

- [backfill-editor-polish-and-fit-grid](archive/2026-12-05-backfill-editor-polish-and-fit-grid/HANDOFF.md)（已归档，2026-12-05）：问题与质量副线 · FIX01 事后补录 UI01 收尾时直接落地的亮／暗两套外观与控件呈现收口（`c6d98b5`），以及适窗重采样单值散射导致的透明网格修复（`8294b39`）。这是事后补录而非实施前放行，独立审阅在实现之后才做；历史门禁、实机与像素专项本次未重跑，`artifacts/ui01-verification/` 缺失。增量规范并入 [desktop-editor-shell](../specs/desktop-editor-shell/spec.md)（新增「编辑器外观不改变照片编辑」）与 [basic-adjustments](../specs/basic-adjustments/spec.md)（新增 FIX01-03 适窗不出现透明网格）；历史未测项不改判。

- [deliver-local-adjustments](archive/2026-12-04-deliver-local-adjustments/HANDOFF.md)（已归档，2026-12-05）：M2 · C07 多选区局部调整（画笔／线性／径向）、schema 3 与编辑上下文失效。C07-01～05 全部有证据：T01–T11 自动化（含 15 条 ignored 专项实跑）＋ T12 真 GUI 主路径（交付方实机验收）；真 RAW 上画笔的专项对照与画笔手势手感未另采，性能卡顿挂账为已知限制，不因归档改判。增量规范并入 [local-adjustments](../specs/local-adjustments/spec.md)（新建）与 [nondestructive-workspace](../specs/nondestructive-workspace/spec.md)（多选区口径）。

- [deliver-desktop-editor-shell](archive/2026-12-04-deliver-desktop-editor-shell/HANDOFF.md)（已归档，2026-12-05）：桌面 UI 副线 · UI01 正式启动、大画布与单右栏，迁入既有编辑、保存与单张出片，并补上亮／暗两套外观。UI01-01～04 真 GUI 与门禁有证据；颜色混合数值提交与失败注入分支的实机重跑为 `untested`，不因归档改判。增量规范并入 [desktop-editor-shell](../specs/desktop-editor-shell/spec.md)（新建）；顺带修复的适窗网格缺陷记在 [basic-adjustments](../specs/basic-adjustments/spec.md) 的证据状态里。
- [deliver-composition-and-color-tools](archive/2026-12-04-deliver-composition-and-color-tools/HANDOFF.md)（已归档，2026-12-04）：M2 · C06 构图、曲线与颜色混合、共享成像计划与生产构建主路径。T01–T11 自动化与 T12 按钮/数字输入路径有证据；系统级拖拽手势与 B11/B12/L02 为 `untested`，不因归档改判。增量规范并入 [composition-and-color-tools](../specs/composition-and-color-tools/spec.md)（新建）与 [nondestructive-workspace](../specs/nondestructive-workspace/spec.md)（构图网格、同构图前后对比与旋转后无损成片口径）。
- [deliver-basic-adjustments](archive/2026-12-03-deliver-basic-adjustments/HANDOFF.md)（已归档，2026-12-04）：M2 · C05 三只圆盘、十四个滑块与共享成像。B11/B12/L02 仍为 `untested`，不因归档改判。

- [establish-nondestructive-workspace](archive/2026-12-02-establish-nondestructive-workspace/proposal.md)（已归档，2026-12-03）：M1 · C04 单张工作区、非破坏编辑与自动保存；第 1／2／3 节全部完成，W01–W07 真 GUI 全有通过证据（含 W07 的预算租约与缓存驻留实采），最终门禁 296 passed／0 failed、22 ignored 逐条专项实跑。增量规范已并入 [nondestructive-workspace](../specs/nondestructive-workspace/spec.md)（新建）与 [macos-image-pipeline](../specs/macos-image-pipeline/spec.md)（`imaging_id`／`plan_id` 分界、别名在接纳点拒绝）；给 C05 及后续的接口与边界见 [11 交接](archive/2026-12-02-establish-nondestructive-workspace/implementation/11-c05-onwards-handoff.md)。
- [establish-macos-image-pipeline](archive/2026-12-02-establish-macos-image-pipeline/proposal.md)（已归档，2026-12-02）：M1 · C03 正式图像读写、RAW 显影、共享渲染及安全单张输出；V01–V22 全部有通过证据（V21/V22 由辅助功能授权后的 AX 真 GUI 自动化收口），39/39 任务完成，增量规范已并入 [macos-image-pipeline](../specs/macos-image-pipeline/spec.md)。
- [validate-adjustment-dials](archive/2026-12-01-validate-adjustment-dials/proposal.md)（已归档，2026-12-01）：M0 · C01 圆盘／滑块对照；C01-01～05 本机单人实测通过，增量规范已并入 [adjustment-dial-validation](../specs/adjustment-dial-validation/spec.md)。
- [validate-tauri-editing-pipeline](archive/2026-12-01-validate-tauri-editing-pipeline/proposal.md)（已归档，2026-12-01）：M0（仅 macOS）Tauri 画布、任务调度与 Nikon RAW 验证；T/R 两线全用例 pass，增量规范已并入 [desktop-editing-feasibility](../specs/desktop-editing-feasibility/spec.md)。
- `2026-11-29-establish-m0-skeleton` 已被上述 change 替代，未实施；旧稿保留在 Git 历史，不列作已归档能力。
