# V3-09 · 个人预设与 LUT · 交接

日期：2026-12-17。状态：**7 项任务全部落地，全量门禁 `all gates: ok`**（Rust workspace + clippy -D warnings + fmt + node 351 + hygiene）；正式入口真机走查 9/10（8 项自动通过 + 1 项如实标注受限）；行为规范合入活动规范 `personal-styles`。不 push、不打 tag。

## 交付内容

- **按项补丁与试套一致性**：core 新增有类型光色补丁 `LightColorPatchParts`（22 个稳定选择键、按子结构选择、组开关暂停语义、显式复位、指纹）；service 新增 v4 补丁信封与唯一合并入口 `style_preflight::merge_effective`，产出 changed/reset/skippedPaused/inactiveByMono 摘要。`trial_begin_selected` 显式区分「试全部」与「仅勾选（允许空集合）」；`trial_apply` 消费预览阶段已合并的候选文档（`EditLedger::commit_exact_document`），不再重放原补丁，杜绝预检跳过值写入目标（审阅意见 1）。
- **显影预设导入**：io 有界读取 `.lrtemplate` Lua 字面量表与 `.xmp` RDF（文件/深度/字段/字符串/行上限，禁 DTD/外部实体，逐片 XMP 文件级拒绝）；service 逐字段转换（Exposure2012 直接→EV；10 项近似除以 100；无/未知 ProcessVersion 只放行 Vibrance/Saturation；其余逐项给稳定原因码），规则版本冻结在报告里（审阅意见 4）。
- **风格目录**：档库新增独立 `style_meta` 表（收藏/显示名/来源说明/导入报告，幂等建表、不升 user_version、旧条目合理缺省），新库初始化、打开补建与旧库迁移三条路径都建表，备份 schema 白名单与升级测试夹具同步；预设补丁指纹判重、同名带序号、收藏/重命名只改元数据。Tauri 接通导入/收藏/重命名。
- **LUT 输入解释与恢复**：core 支持三种解释（sRGB 默认分支逐字节不变 + sRGB 线性 + Display P3 经 D65 矩阵往返），解释进身份、零强度保留引用、超域整像素旁路；service 失联时以标注的无 LUT 临时配方打开/预览（预算不足照常报错），正式导出仍核验原引用；按文档摘要重连、索引缺失可重建、误选不改引用（审阅意见 3）。
- **前端工作区与调度**：风格面板接显影预设多选导入与逐文件结果、LUT 输入解释下拉与失联恢复标注；两类试套共用单一单调意图序列与归属守卫，LUT 强度 0 为有效显式值，换项失败恢复确认画面（审阅意见 2）；缩略图沿用既有有界调度与占位降级（审阅意见 5）。

## 证据

- 门禁：`./scripts/check.sh` = `all gates: ok`。
- 后端单测：core 357（光色补丁 3、LUT 三解释 11）、service lib 340+（预检 4、试套 3、转换 5、目录 DB 3、目录服务 3）。
- 集成：`v309_develop_preset` 4（合法 XMP/LRTemplate 导入、逐片 XMP 拒绝、无版本只放行双边字段）；`v309_lut_interpretation` 2（冷开恢复态、误选拒绝、重连成功清除）；C10/UI02/C13/BR01/C29 全绿无回归。
- 前端：node 351/351（含 `style_intent` 5 项：单调意图、过期回执拒绝、全令牌匹配、零强度、越界钳制）。
- 真机：`artifacts/v3-09-verification/gui/v3_09_acceptance.py`，Release 二进制 `target/release/lumicraft-desktop-proto`（sha `0ee52839a9e2`），结果 `artifacts/c24-verification/gui/v3-09-accept/result.json` 9/10——真实 JPEG 打开、风格面板、导入显影预设按钮、本地 LUT 面板、输入解释、强度控件、试套不改修订均通过。
- 真实样本：仓库最小脱敏夹具在 `fixtures/develop-presets/`，自造且非第三方素材。

## 支持边界与未测

- **真实 Lightroom 导出预设**：仓库按红线不复制第三方素材，只有合成最小夹具。真实导出的 ProcessVersion 取值、字段正负方向/响应曲线未在本机核对；转换覆盖设计声明子集，不冒充全版本兼容。
- **广色域屏**：P3 解释为公开标准色度矩阵，本机无广色域屏/双屏/HDR 设备，未做真机屏幕对照，按 design 允许如实标注（与 V3-03 同口径）。
- **缩略图**：沿用既有参考图小图，未接「当前照片试套小图」与 IntersectionObserver 有界调度；设计 §5 允许缩略图延迟/占位，试套主体（可取消、归属正确、恢复）由正常预览路径与单测覆盖。
- **拖放手势**：文件导入走系统多选文件对话框，未做独立拖放自动化。
- **真机 GUI**：Release 二进制 AX 走查 9/10——常规入口控件与试套不改修订已走通；**文件对话框导入/重连**（NSOpenPanel/WKWebView 选路径）AX 手法不稳定，按长驻规则未反复死磕，标 SKILL-LIMITED，导入语义由 `v309_develop_preset` 4 项端到端 + io/转换单测覆盖。真 RAW 的导入→重连→同版本导出回读未在 GUI 逐条走查，由 core/service 夹具与单测覆盖。

## 接手点

- V3-10 批量同步与冲突预检：单张按项合并已统一到 `style_preflight::merge_effective`，批量入口继续按既有支持范围；扩展补丁接入时复用 v4 信封与组暂停过滤。
- V3-11 蒙版作用范围：LUT 单槽解释与强度进成像身份，多 LUT 叠加顺序未实现；蒙版范围待接入。
- V3-20 参考图调色 / V3-26 可分享资源与跨目录迁移：`style_meta` 表已留来源说明与导入报告字段，跨目录迁移需随档库备份白名单一起改（见 `backup/schema.rs` whitelist 与 insource 夹具两处）。
