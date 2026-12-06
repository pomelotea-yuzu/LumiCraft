# FIX03 · 独立提案审阅

**结论：赞成单独立项，当前稿不宜开工。** 模块边界可行，不需要扩大产品范围；FIX03-R01／R02（P1）需先改清现行语义和取证方法，其余可在原四个验收主题内闭环。基线为 BR03 归档提交 `326f6a6`。本轮按仓库流程做静态审阅，未实施、未跑测试或全量门禁；本文不是实施授权或验收证据。

## FIX03-R01｜P1 · 在办与终态重试不能共用「不重新绑定」的验收表述

**依据：** [FIX03-03](specs/export-workflow/spec.md#L19-L22) 要求重试不重新绑定外部资源，但 [在办分支](../../../crates/lumicraft-service/src/batch_export.rs#L705-L754) 和 [终态分支](../../../crates/lumicraft-service/src/batch_export.rs#L760-L848) 有意不同：在办沿同一驱动复用活票绑定，终态只保留原票约束，[归还票内资源](../../../crates/lumicraft-service/src/batch_export.rs#L899-L930) 后按原引用重验候选、重新租用。BR02 的[终态证据](../../../crates/lumicraft-service/tests/br02_external_inputs.rs#L601-L644) 验证的是错内容失败且原回执不变、等效表示可恢复，不是禁止访问提供者。

**建议：** FIX03-03 分开验「在办不再定位候选」和「终态只按原引用重取并严格校验，允许等效表示，不采纳新内容」；两者执行都只消费交给 `execute_frozen` 的绑定，不读实时编辑。旧单张在 `submit_export` 用 `compile(Full)`，其 [编译入口](../../../crates/lumicraft-core/src/plan.rs#L997-L1013) 不提供外部绑定；仅验其原确认快照及原片重验，不要求旧入口新增外部资源接纳能力。不得为满足草案字面改变 BR02 的重试/租约策略。

## FIX03-R02｜P1 · 现有批项没有提案假定的发布屏障；不能靠睡眠证明取消或在办重试

**依据：** [D2/D3](design.md#L9-L17)、[FIX03-02](specs/export-workflow/spec.md#L14-L17)。`FaultPoint::BeforePublish/AfterPublish` 在[旧单张](../../../crates/lumicraft-service/src/lib.rs#L2135-L2154)，不在[冻结执行](../../../crates/lumicraft-service/src/lib.rs#L2165-L2259)。C11 的 [stop 测试](../../../crates/lumicraft-service/tests/c11_export_workflow.rs#L205-L224) 在驱动前停止，只证 `NotRun`，不证正在执行项的发布两侧。BR02 的[在办重试](../../../crates/lumicraft-service/tests/br02_external_inputs.rs#L479-L567) 和[单项释放](../../../crates/lumicraft-service/tests/br02_external_inputs.rs#L647-L728) 用了批项不经过的 `BeforePublish` delay，实际靠轮询撞窗口；历史记录的 `pass` 不能代替 FIX03 的定点交错。另，[旧单张迟到取消用例](../../../crates/lumicraft-service/src/lib.rs#L3766-L3784) 是 `run_export` 返回后才发取消，并非命中 `mark_published` 后、`finish` 前。

**建议：** T01 先标清测试实际命中的相位；旧单张复用已有发布前和 `TooLate` 取证，C11 区分 `NotRun`、执行已观察取消、以及发布成功仍记 `Published`。写清发布截止是 `Staged` 的成功 `hard_link`，没有「只要 stop 请求早于 link 就保证取消」的新承诺（驱动领取后的 cancel 重置、末次检查至发布的窗口均保持）。如必须定点命中批项发布两侧或证明在办重试，立项时明确最小、仅测试的同步办法：例如停住唯一驱动，在已记录 A 可重试失败且仍在办时注入重试，断言同驱动继续、提供者调用数不增、读回是原像素；不能用 sleep/无界轮询，也不能为回归新增生产取消点或修调度。若现有测试接缝确实无法覆盖且需要越过提案定界，按 proposal 先停并请用户确认测试范围，不把近似证据算为通过。

## FIX03-R03｜P2 · 锁定最小默认格式覆盖，不把旧重夹具或 PNG 结果当作 JPEG 基线

**依据：** [FIX03-01](specs/export-workflow/spec.md#L9-L12)、[D3](design.md#L15-L17)。`shared_targets` 的出片对照是 [旧单张 PNG](../../../crates/lumicraft-service/tests/shared_targets.rs#L98-L126)；`cold_delivery` 的 Full JPEG 在 [`#[ignore]` 的 9000×5000 本地夹具](../../../crates/lumicraft-service/tests/cold_delivery.rs#L114-L164)，且以地标容差 12 取证。BR01 的默认[冻票 Fit 用例](../../../crates/lumicraft-service/tests/br01_service.rs#L120-L176) 有 PNG 全图读回和实缩；C11 的[不放大用例](../../../crates/lumicraft-service/tests/c11_export_workflow.rs#L147-L183) 两张图都小于 2048，不证实缩。批项 Full 与 Fit 的 JPEG 并非一个写出分支。

**建议：** 在 T01 将「旧单张 Full PNG/JPEG、冻结 Original PNG/JPEG、冻结 Fit2048 PNG/JPEG」明确为默认定点取证的调用/格式格子；已有符合条件的证据先复用，仅给缺口补同一个参数化合成夹具，不做每格 × 大小 × 构图的笛卡尔积。用窄长图做实缩，小图复用不放大断言；夹具含非对称方位、足够大的平坦区和半透明色块。对同一构建、同一冻结快照独立编译对应目标、执行 core 作参考，核对实际执行计划身份（接纳时的 ID 自比不是执行证据）、尺寸、PNG 解码 RGBA8；JPEG 按 [C03-V13](../../specs/macos-image-pipeline/spec.md#scenario-c03-v13-jpeg-按有损成片检查) 的可读 sRGB ICC／方向／线性白底检查，并复用 [平坦块每通道 ≤5](../archive/2026-12-02-establish-macos-image-pipeline/implementation/16-publish-and-regression.md#L89-L91) 的既有口径。不要拿两个被搬迁的编码路径互证，也不要转成跨二进制字节对比或重跑 RAW／GUI。

## FIX03-R04｜P2 · 验租约应区分临时执行量、工作图缓存和票据持有量

**依据：** [单张](../../../crates/lumicraft-service/src/lib.rs#L2087-L2154) 的 `_scratch` 与工作位活到发布/返回，Full JPEG 的 RGB/编码租约留在写出辅助；[批项](../../../crates/lumicraft-service/src/lib.rs#L2189-L2259) 的工作位也跨发布，`_scratch` 在 Full/Fit 各分支结束时释放，Fit 编码租约仅随其写入分支。`working_for` 允许 [显影工作图由缓存持有](../../../crates/lumicraft-service/src/lib.rs#L2523-L2589)，而 [批项驱动](../../../crates/lumicraft-service/src/batch_export.rs#L584-L612) 在可重试失败后有意保留活票的输入；不能断言所有计数相对任意冷执行前都回到零。

**建议：** D2/T02 点名保留上述作用域，不统一 RAII 位置；FIX03-02/T01 验可比的预热基线下 `export_slot`/`encode` 与临时 Work 归还、原单张 gate 和批位按所属生命周期释放、终态外部租约归还，并与活票重试持有区分。复用 [C08 已有单张取消临时租约用例](../../../crates/lumicraft-service/tests/c08_budget.rs#L168-L226)，写盘侧复用 `DuringWrite`/冲突检查明确定点、稳定码及临时文件/原片/既有成片；[底层 writer 返回 ENOSPC 的分类覆盖](../../../crates/lumicraft-io/src/output.rs#L721-L793) 和 service 注入的空间不足要分别记证据，不要求真实填盘。

## FIX03-R05｜P2 · 模块与可见性成立，顺带纠正会误导下一位维护者的 rustdoc

**依据：** [D1](design.md#L3-L7)、[接纳、单张执行及冻结执行](../../../crates/lumicraft-service/src/lib.rs#L1989-L2259)、[C11 `execute_ticket`](../../../crates/lumicraft-service/src/batch_export.rs#L939-L956)。crate 根的私有 `mod export_exec;` 内另一个固有 `impl EditorService` 可访问父模块私有字段/助手；`run_export` 与 `execute_frozen` 保留 `pub` 就保留现有方法路径，其他被搬助手仍可私有。`same_file`、`working_for`、`lease_source_scratch` 留根不需要扩大权限，也不需要壳转发。现有 `execute_frozen` rustdoc 却写了「单张旧入口与 C11 批次共用」，与当前调链和 D2 相反。

**建议：** T02 将注释修为 C11 冻结票执行（C11 自身的 Current 单项也走该链，不等于旧 `run_export`）；保留现有对外方法、类型路径及 `pub use`，不新增 `pub(crate)`／`pub mod`。导入按使用点迁移，例如 `Staged` 可搬，`reopen_and_verify` 在 `batch_export::retry_retired` 等仍通过 crate 根引用，不能与执行独占导入一并移掉。可以把这项约束落在 D1/T02，不必改产品 spec。

## FIX03-R06｜P2 · BR03 边界正确；原单测不等同于「重开＋两条出片」

**依据：** [BR03 归档交接](../archive/2026-12-06-align-analysis-results/HANDOFF.md) 与 [FIX03-04](specs/export-workflow/spec.md#L24-L27) 的产品边界一致。`br03_04_legacy_local_path_stays_analysis_free` [实际](../../../crates/lumicraft-service/src/br03_tests.rs#L548-L589) 在同一夹具内确认手工选区、比对预览并验证供应者未调用/预览票无绑定；没有重开存档，也没有两路出片读回。当前源码真正带分析的 [试验编译与渲染分支](../../../crates/lumicraft-service/src/lib.rs#L524-L587) [不经出片入口](../../../crates/lumicraft-service/src/lib.rs#L2456-L2499)。

**建议：** T01/T03 写清证据拼接：跑 BR03 定点单测证预览/确认，复用 [`local_regions_survive_reopen_with_breaks_and_continue_editing`](../../../crates/lumicraft-service/tests/edit_session.rs#L1005-L1141) 证存档重开/续编，双入口以 FIX03-01 的执行证据及静态调用链核对 `compile(Full)` / `compile_with_inputs`、不走 `render` 的 `Some(analysis)` 分支、不访问分析槽/供应者。不要把 BR03 单测写成已经执行导出，也不要引入蒙版持久化、测试供应者产品化或带分析冻结票。

## FIX03-R07｜P2 · 主规范格式归一应显式写进 T04，而不是留到归档失败才处理

**依据：** [T04](tasks.md#L8) 目前只写合并增量；[现行 C11 主规范](../../specs/export-workflow/spec.md#L1-L32) 缺 `## Purpose`、沿用增量标题 `## ADDED Requirements`，其中 C03-V13 链接保留了不适用于现主规范位置的相对路径。主 agent 已在临时副本验证：只补符合严格校验的 Purpose、改为 `## Requirements`、修正已有 V13 链接，就能 strict validate 后合并/archive；五个 C11 与四个 FIX03 场景均保留。本审阅未重复运行该机械验证。

**建议：** T04 把上述格式归一、验证和核对场景保留列为合并前置，不借机重写历史 C11 语义，也不将该归一化提前当作产品实施。现有四份草案、Q-007、索引与未勾选项的「审阅中」状态符合流程；按 [工作流](../../../docs/development/workflow.md#L23-L31) 由作者逐条回应并写 `review-response.md`，审阅闭环并获用户实施授权后才执行 T01；本审阅不代答、不审批开工。

## 复核结论

2026-12-06 · 同一独立审阅者复核 [作者回应](review-response.md) 及修订后的四份提案文件：**FIX03-R01～R07 均已在提案层闭环，无阻断。**

- **R01/R02：** 在办重试由同一驱动复用活票、不再次定位；终态只按原引用重验、重取和重租，拒绝异内容而不改原回执。D4 的相位与源码一致：领取前验 `NotRun`，冻结执行在末次取消检查前用有超时的锁外握手验 `Cancelled`，成功返回后、结果登记前停止仍验 `Published`；在办重试停在已登记可重试失败、尚未消费 `retry` 的锁外位置。旧单张的 `TooLate` 按实际发布后相位记证据，不拿它代替批项。探针仅在 `#[cfg(test)]` 构建生效，应由 crate 内单测驱动；不以睡眠或轮询证明相位，不改生产调度、检查点或截止语义。
- **R03～R07：** 已明确默认 Full/Fit 双格式与独立读回判据、各类租约归还、私有模块和原 API/rustdoc、BR03 重开与出片证据分开，以及 T04 的主规范机械归一前置。审阅记录中的 C03-V13 相对链接及其锚点已核对，无需修改。

**仅提案审阅通过，未获实施授权。** T01～T04 仍待执行；本轮未跑门禁，不是实施或验收通过记录。
