# BR03 · 实施与验收记录

2026-12-06。T01–T12 全部完成；四个判据 BR03-01～04 全部 `pass`。证据来自同一构建的自动化，集中在 `crates/lumicraft-service/src/br03_tests.rs`（service 内部单元测试，可装合成供应者）与 `crates/lumicraft-core/src/analysis.rs` 的私有单测；不重跑历史 RAW／GUI／格式矩阵，也不把真实供应者与持久化算作通过。

## 判据逐项

| 判据 | 结果 | 命令与证据 |
| --- | --- | --- |
| BR03-01 非对称软蒙版在不同目标上指向同一区域 | `pass` | `cargo test -p lumicraft-service --lib br03_01`：`br03_01_asymmetric_coverage_lands_on_source_pixels_and_ids_track_content` 用 15×12 低分辨率非对称蒙版（S 中矩形偏移 `[6,21)×[5,17)`），独立参考按 S 像素中心 `2^(EV×w)` 加权后比对 100% 非零偏移取片逐字节（≤1 LSB），矩形外与无绑定帧相同，同上下文 Region 与 Full 对应像素逐字节相同；`br03_01_rotated_fit_matches_independent_weighting_then_original_sampling` 先加权再走原构图／缩小规则，验证四分之一转＋2.5° 细转的 Fit 输出；身份断言固定目标换内容时 `imaging_id`／`plan_id` 都变而 `develop_key` 不变，无绑定计划身份保持旧值。`cargo test -p lumicraft-core --lib analysis::tests` 固定点验证错轴、半像素偏差、边缘钳制、单行单列与非法几何／长度／值域明确拒绝。 |
| BR03-02 切图、输入回退和迟到回执不串用 | `pass` | `cargo test -p lumicraft-service --lib br03_02`：`late_receipts` 用屏障停在「账本已改、镜像未发布」，放行旧成功不得安装，随后可重新分析；`aba_taken_binding_draft_mismatch_and_wrong_type` 覆盖同图 K→K′→K（经撤销）、切图换激活后重交已取出绑定、确认键未变但草稿上游 EV 不同的消费被拒且不使确认态分析重算、错结果类型经窄编译入口被拒。旧错误回执走同一 `AnalysisState::install` 分支；不在途的旧票不会改编辑或存档。 |
| BR03-03 下游变化不触发重复分析且资源有界 | `pass` | `cargo test -p lumicraft-service --lib br03_03`：`downstream_changes_do_not_reanalyze_and_budget_is_bounded` 记录供应者调用数——局部强度／构图／视口变化前后均为 1，真实显影输入变化后为 2 且实收请求键改变；`budget_refuses_mask_before_provider_allocation` 用 `max_work_bytes=1600` 与并发 Work 占用，验证蒙版在分配前拒绝、供应者填充次数为 0、预算明确拒绝且释放后可恢复。`cargo test -p lumicraft-service --lib analysis::tests` 验证同键就绪复用、同键在途只回报同一票、异键报忙不排待办、真实键或激活变化推进代次。 |
| BR03-04 旧局部编辑无需分析即可继续使用 | `pass` | `cargo test -p lumicraft-service --lib br03_04_legacy_local_path_stays_analysis_free`：安装合成供应者前后，手工选区的重开、继续确认与同目标成像照常执行，像素按既有路径变化，供应者调用数为 0，正式预览票不带分析绑定；无供应者时分析槽恒空。正式单张导出与 C11/BR02 批票代码路径不查询分析槽、不带蒙版、不等待分析。 |

## 门禁

- `./scripts/check.sh`：`hygiene: ok`、`fmt: ok`、全 workspace clippy／test 通过、node 测试通过，末行 `all gates: ok`。
- 新增自动化：core 侧 `analysis.rs` 三个私有单测；service 侧 `br03_tests.rs` 七个内部单测，全部通过，无 `ignore`。
- 既有 C05–C12、BR01/BR02 测试随全量门禁复跑，无回归。

## 接缝位置（给 C14／C18）

- 类型与采样：`crates/lumicraft-core/src/analysis.rs` — `AnalysisRequestKey`、`CoverageRect`、`CoverageMap`、`AnalysisBinding`，S 像素中心取权重与全部校验。
- 窄编译入口：`RenderPlan::compile_with_analysis` 在 `plan.rs`；执行侧由 `ImagingConfig::analysis` → `Composition.analysis` → `LocalOps::compile_with_analysis` 落到既有局部曝光（`exec.rs`、`local.rs`）。正式 `compile`／`compile_with_inputs` 不带绑定，身份不变。
- 服务仲裁：`crates/lumicraft-service/src/analysis.rs` 的 `AnalysisState`／`AnalysisTicket`／`ReadyAnalysis`／`AnalysisProvider`；`ServiceState.analysis` 与账本同锁，写点在 `accept`、四类确认／撤销／重做与 `trial_apply`。
- 消费与寿命：`EditorService::{analysis_key_locked,request_analysis_for_test,consume_analysis_for_test}`、`PreviewTask.analysis` 与 `PreviewGate::complete` 的代次复核；蒙版租约随预览票的最后持有者归还。
- 隔离测试接线：`install_analysis_provider_for_test` 只在 `#[cfg(test)]` 存在，产品构建没有供应者入口。

## 已知边界

- 只有一类合成覆盖度图与一个固定 EV 测试消费者；不接系统 Vision、真实模型、人物身份／关键点、深度、修边或蒙版编辑界面。
- 不在本 Change：确认与存档字段、重开后的蒙版持久化、带蒙版的正式导出冻结与批次绑定、导入 GUI、RAW／实机与跨构建 RGBA8 对照。首个实际消费 Change（C14／C18）按自己的验收补这些证据。
- 失效任务「真实退出前仍占在途位」与「计划仍持有时租约不提前归还」由单槽状态与 `Arc<BudgetLease>` 随票持有的结构保证，已有屏障／额度场景间接覆盖；没有单独量测平台供应者内部内存或抢占行为，不把它写成已验证承诺。
- 摘要沿用项目 FNV-1a 长度前缀口径，是可对照身份而非抗篡改指纹。
