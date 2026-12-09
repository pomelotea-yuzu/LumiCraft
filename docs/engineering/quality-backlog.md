# 问题与质量副线 · 台账

这是用户反馈、已知缺陷和历史挂账的统一入口。`Q-001`…标识单条问题；`FIX01`…标识实际立项的 Change，一个 Change 可收同一根因或同一流程的几条问题。入账不等于确认缺陷、已排期或已授权开工。

## 怎么收和关

- **登记：** 一句话写现象及影响，链接原反馈、复现或旧记录；知道时附构建、环境、步骤及期望。不要求用户先定根因或代测，交付方负责补复现。重复反馈挂同一条，不另开任务。
- **分流：** 当前 Change 直接造成的回归或本轮必验缺口，由该 Change 收口。既有行为出错、明显卡顿及已承诺但明确挂账的事项可归 FIX；正常行为的布局／动线改进归 UI，新能力归 C。纯补验可并入后续已有验证工作，不为补记录发明实现任务。
- **排序：** 原片／编辑丢失、错误成片、崩溃或主流程阻断先判并优先处理；其他按影响和复现频率排，可以等相关改动稳定再做。同一问题只指定一个交付 Change；若是首发必验，C12 引用结果，不能因转入台账而免验。
- **关闭：** 台账只保留状态和产物链接，判据与证据由交付 Change 按[开发流程](../development/workflow.md)记录。修复应有针对性回归；补验保留原判据，只有自动化不到位才加必要实机。处理状态用「待确认 → 待处理 → 处理中 → 已关闭」，可标「受阻」并写原因；`untested` 是证据状态，不代表已发现 Bug，也不随排期改成 `pass`。

## 当前待办

| 编号 | 问题或挂账 | 当前状态／去向 | 来源 |
|---|---|---|---|
| Q-001 | 大图上局部画笔与拖动预览掉帧 | **已关闭**（2026-12-05）。[FIX02](../../openspec/changes/archive/2026-12-05-fix-local-preview-lag/HANDOFF.md) 已归档：覆盖反馈 p95 228/286 ms → 1/1 ms，确认 p95 → 220/266 ms；两工具固定区 RGBA 均变化；导出重叠快照逐像素一致、新确认可分辨。证据见 [FIX02 验证](../../openspec/changes/archive/2026-12-05-fix-local-preview-lag/implementation/verification.md) | [C07 交接](../../openspec/changes/archive/2026-12-04-deliver-local-adjustments/HANDOFF.md#2-证据状态如实) |
| Q-002 | B11 GUI 性能、B12 首盘 A/B 与 L02 初次使用证据不足 | `untested`；C12 首发前必补。Q-001 后续性能证据符合 B11 原判据时可复用，不代替 B12／L02 | [C05 交接](../../openspec/changes/archive/2026-12-03-deliver-basic-adjustments/HANDOFF.md#2-证据状态如实) |
| Q-003 | 构图、曲线与颜色混合的部分真实拖动未取证 | `untested`；待相关工作区实机轮次逐项复用有效证据，按钮和输入框结果不代替真实拖动 | [C06 交接](../../openspec/changes/archive/2026-12-04-deliver-composition-and-color-tools/HANDOFF.md#2-证据状态如实) |
| Q-004 | UI01 颜色混合数值提交与保存／导出失败分支未取实机证据 | `untested`；分别随相关面板、保存或交付变更确认是否仍需补测，保留已有效的故障自动化 | [UI01 交接](../../openspec/changes/archive/2026-12-04-deliver-desktop-editor-shell/HANDOFF.md#2-证据状态如实) |
| Q-005 | 真 RAW 上画笔的专项同快照像素对照未单独取证 | `untested`；有相关成像变更或发布验证时合并一次，真 RAW 线性和合成图的既有证据不代替画笔专项 | [C07 交接](../../openspec/changes/archive/2026-12-04-deliver-local-adjustments/HANDOFF.md#2-证据状态如实) |
| Q-006 | 正式导出面板把 `ExportScope` 发成裸字符串，服务按内部标签枚举拒绝，GUI 出片失败 | **已关闭**（2026-12-06）。`export_ui.js` 改发 `{"scope":"current"|"all"}` / `{"scope":"selected","selected_ids":[…]}`；Node 形状断言与 Rust serde 往返测试同步。BR01 取证时顺手修复，单独提交，不属 BR01 成像范围 | 本轮 BR01 候选成片取证（`invalid args req … expected internally tagged enum`） |
| Q-007 | 服务根文件混放出片执行、编辑与预览，定位出片维护点需跨多段代码 | **已关闭**（2026-12-06）。[FIX03](../../openspec/changes/archive/2026-12-06-isolate-export-execution/HANDOFF.md) 把旧单张与 C11 冻结票两条执行链及专用辅助搬到 `crates/lumicraft-service/src/export_exec.rs`，公开 API、接纳调度、输出行为和历史未测状态不变；FIX03-01～04 有证据，门禁全绿 | BR03 归档后的 `crates/lumicraft-service/src/lib.rs`（基线 `326f6a6`） |
| Q-008 | 正式所选／整组出片仅传非当前照片 ID，确认后切方案可能出票给另一方案 | **已关闭**（2026-12-08）。[FIX05](../../openspec/changes/archive/2026-12-08-fix-batch-export-confirmation/HANDOFF.md) 已归档：旧端 `eddab65` 定向复现命中 B；修后清单／严格冻结／逐项失败生效，读快照前与读快照后均不出错票；真 GUI 16/16、门禁全绿。是 C30 正式批项接入前置，不重开 C26 | [C30-R01 静态审阅](../../openspec/changes/archive/2026-12-08-share-image-recipe-and-execution-plans/review.md) |
| Q-009 | RAW 上拖动曝光滑块手感卡顿，同类软件明显更跟手 | `待处理`。用户 2026-12-08 在 C30 Release（`_DSC3073.NEF`，100% 视图）实测反馈。根因已定位为设计取舍而非回归：`exposure.ev` 进 RAW `develop_key`，每格改动都全尺寸重显影 5568×3712 的 NEF（`crates/lumicraft-service/src/lib.rs::working_for`、`crates/lumicraft-io/src/decode.rs::develop_raw_with`）；`apple.rs` 每次新建 `CIContext`（注释已挂账复用待实测）；没有架构允许的「拖动近似帧→松手收敛」通道。与 Q-001（局部画笔覆盖反馈）不同根因，不复用其结论。去向：作为 **C23 真实负载收口**输入，考虑降采样代理／松手收敛、`CIContext` 复用，判据须守住准确帧与预览出片同语义，不降质换速度 | 用户本轮真 GUI 反馈（2026-12-08）；架构定稿 §画布「拖动近似只用于通过验证且明确标识的阶段，松手后收敛到准确帧」 |
| Q-010 | 新版应用图标未进入正式构建，包内仍是占位渐变图 | **已关闭**（2026-12-09）。[C14](../../openspec/changes/archive/2026-12-08-deliver-local-person-selection/HANDOFF.md) 核验权利人授权与母版摘要，候选脚本改为从获准的 1024×1024 RGBA 母版派生全套图标；同包 DMG 解出的 512／1024 档有效，Finder 预览为新版图标，真 GUI 33/33 | 用户 2026-12-08 反馈；`artifacts/c14-verification/build-identity.json` 与 `artifacts/c14-verification/t15/finder-dock.png` |
| Q-011 | 支持 Canon CR3 作为读片与显影输入 | `待处理`（新能力）。当前读片兼容已覆盖 JPEG/PNG/静态 HEIC/16-bit TIFF 与一张 NEF 回归，CR3 尚未验证。用户 2026-12-08 提供本机 CR3 样片但明确本轮不用；C14 首版只用普通单人 JPEG，不代签 CR3。后续按 C25 同类读片兼容开独立 Change，需覆盖三入口、编辑、重开与全尺寸成片 | 用户 2026-12-08 反馈；本机样片只做验收，不入库 |
