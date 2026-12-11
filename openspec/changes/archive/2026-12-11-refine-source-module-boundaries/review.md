# 源码模块边界整理 · 独立技术审阅

**结论：修订后复审，当前不放行实施。** 认可按职责拆分、保留内聚长文件，不改变 V2 范围或 C23/C24 放行归属。审阅基线为 `eb9e902`（含 UI03 `237a0a1`）；核对提案、现存源码、主规范和相关归档，另用 `cargo metadata --offline --locked --no-deps --format-version 1` 核对 Cargo target。未运行测试或 Release；不评桌面产品或 GUI。

## SC-R01 · 阻断：SC-03 要把同构建参考和两个 Release 的读回分成两条证据

**问题。** D3 的“冻结基线”没说明哪些是独立同构建参考，哪些必须在移动前从当前基线导出。`br01_reference` 对的是锁定的旧编排夹具，不是当前 C17/UI03 全路径；而同一候选构建中比较两条都经过新取样核的路径，也可能一起错。另，计划算出的足迹不能证明执行实际读了哪些块（[C31-02](../../specs/macos-image-pipeline/spec.md#scenario-c31-02-同目标同构建的整图参考对照)）。

**最小改法。** T01 固定同批输入、绑定/修订、原始目标参数与块/带参数，记基线提交、工具链、构建配置、产物身份；在动源码前留一份当前基线 Release 成片。SC-03 分别要求：(1) 候选同构建对独立旧参考，等目标 RGBA8 逐通道零差；非零偏移 Region 对同坐标 Full，缩小 Fit 只对同网格、同采样的 Fit；细转半透明和高光保留 C31-02 的工作锚点判据（每通道差 `≤2e-6`、见证高光 `>1`）；复用正式路径的实际块读/求值证据，不只比计划字段。(2) 两个同机同配置 Release 的代表 PNG 独立读回，仅在 [BR01-02](../archive/2026-12-06-preserve-v1-imaging-plan/specs/macos-image-pipeline/spec.md) 适用的跨构建比较中允许 RGB 各通道最大绝对差 `≤1`，alpha、尺寸、方向、色彩标记不放宽。三层身份、阶段顺序、代表足迹与块键精确比较；不重生历史夹具，不另加 GUI 矩阵。缺适用参考或可比基线时不报通过。

## SC-R02 · 阻断：存档可拆文件，不可拆事务所有权

**问题。** [开库](../../../crates/lumicraft-service/src/archive.rs#L492) 是先取得工作区锁、只读识别旧版、验证备份并按现有链迁移，之后才配置 WAL/FULL；[迁移链](../../../crates/lumicraft-service/src/archive/variants.rs#L169) 不是一笔可任意合并的事务。`variants` 的事务内助手 `save_exact_variant_in` / `commit_barrier` 还被人物、皮肤、形变和[美妆附件](../../../crates/lumicraft-service/src/archive/makeup_mask.rs#L340)共用；附件插入、确切方案行更新与提交必须共用一笔事务。SC-02 的“无新增写入”没分成功和拒绝，也验不到坏方案头留下孤儿附件或提前应答。

**最小改法。** D2 先只抽迁移/建表到 `archive` 私有子模块，保持版本步进、备份、错误及开库顺序；原事务所有者继续传 `&Transaction`，不另开连接或二次提交。明确确切方案/修订/token 条件写、提交前屏障、提交后回执不可拆；助手如移动，只向 `archive` 家族可见。SC-02 区分正常成功写与失配回滚；T03 指定 `c26_variants`、`archive_crash` 的提交前/后两腿，以及 `ui03_contracts` 与一条带附件的失配回滚/冷开验证。若现有夹具只看错误码，就补断言方案头、修订和附件表均未被改写，不扩成版本矩阵。

## SC-R03 · 阻断：帧与批票的租约归属缺少可区分的见证

**问题。** [`hold_frame`/`hold_lease`](../../../crates/lumicraft-service/src/lib.rs#L1420) 同 key 保留原租约，退还重复登记的新租约；只有账本认可的 ACK 才退原租，到期只隔离、不退租。现有 [`frame_lease_rehold_releases_previous_lease`](../../../crates/lumicraft-service/tests/frame_accounting.rs#L199) 用相同字节数，换掉旧租约也会通过，注释还与现实现相反。批导也不能只用“原票重试成功”概括：在办复用冻结票并由同一驱动重领；[退役重试](../../../crates/lumicraft-service/src/batch_export.rs#L1594) 锁外按原票重验源与绑定/计划，回锁复核 attempt 后才改指定行；[收尾](../../../crates/lumicraft-service/src/batch_export.rs#L1787) 清除在办持有，保留同批其余有效原票。

**最小改法。** SC-02/T03 固定谁持有租约、哪把锁仲裁以及在哪个分支退租。帧的重复登记用两种不同额度判定留下的是原租约，再核对正确 ACK 退一次、已到期的同 key 晚 ACK 不退租（复用 `frame_accounting` 和账本测试）。批票保持完整的领取、锁外重验/回锁复核、发布与收尾作用域，不把持租对象复制进退役状态；复跑 `c13_lut_retry_freeze`、`ui03_contracts` R06/R07 和现有取消/计费接缝，核对坏依赖或错 attempt 不派工、不改原回执/已发布文件，合法重试可以重验和重新执行。用有区分力的持有量/退租断言，不以终态成功替代。

## SC-R04 · 必改：明确私有边界，不用扩权或复制配方完成搬迁

**问题。** [`RenderPlan::from_recipe`](../../../crates/lumicraft-core/src/plan.rs#L2089) 直接使用 `ImageRecipe` 的私有 canonical 输入；`geometry` 等还直接读私有字段。把两个类型平移成兄弟模块并不是只改 import，扩大字段可见性或再解释快照都破坏 D1。类似地，美妆通过皮肤侧的 [`observe_landmarks`](../../../crates/lumicraft-service/src/skin.rs#L245) 共用 Vision 观测与版本来源；I/O 的 [`rotate` 和两组 decode 单测](../../../crates/lumicraft-io/src/decode.rs#L905) 也有 test-only/私有依赖。

**最小改法。** D2 标明定义和私有状态留在哪一层：优先把完整 impl/函数放进所有者的私有子模块，跨边界只给必要的窄方法或父模块可见入口；保留 `plan` 与 crate 根现有公开路径、错误次序及一次配方解释。`exec` 只下沉纯取样核，不挪坐标回投、alpha/分带累计边界；`decode`/`neighborhood` 测试继续作原模块 `#[cfg(test)]` 子模块，保留各自独立参考。皮肤/美妆只划候选生成与服务仲裁，保留单一观测桥、版本/坐标/点序/溢出拒绝与非 macOS fail-closed；T03 点跑 C15/C17 的候选失效、确认与冷开契约。需要公开私有字段或重拉跨层状态才可搬的候选，保留并写理由。

## SC-R05 · 必改：测试发现按 target 和完整名字比较，还要验证精确选择真的命中

**问题。** SC-04 的“一对一”尚未规定如何检测。移动 `mod tests` 下的用例，即使函数名不变，libtest 全名也可能变。这里不是假设：[`c32_publish_journal`](../../../crates/lumicraft-service/tests/c32_publish_journal.rs#L251) 用当前测试二进制和 `--exact c32_crash_child_export` 调子进程；[`archive_crash`](../../../crates/lumicraft-service/tests/archive_crash.rs#L20) 依赖 `CARGO_BIN_EXE_archive_child`。只比用例数或只看筛选命令退出码不足。

**最小改法。** T01/T05 用 `cargo metadata --locked --offline --no-deps --format-version 1` 对照 target；各受影响 crate 以 `cargo test -p <crate> --lib -- --list` 和 `cargo test -p <crate> --test <target> -- --list`（各加 `--ignored` 另列一遍）导出 `crate / target / 完整用例名 / 默认或忽略`。同 OS、target triple、features/profile 下做一对一映射；平台条件项单列，不能用 Darwin 清单代签可移植分支。保留固定子进程名和二进制名，核对活动过滤/命令非零命中，并实际复跑崩溃父测试。忽略专项只跑受影响且有输入的代表项，保留 ignore 理由；断言和阈值另外看 diff，不从清单推断。

## SC-R06 · 必改：探针要验证旧入口及触发点，而非只有文件存在或编译通过

**问题。** [门禁](../../../scripts/check.sh) 的 Clippy `--all-targets` 不会执行 example 的 `main`，也不覆盖 `scripts/probes` 下的独立 Swift/Rust 工具。源码还区分三种入口：`compile_with_probe` / `export_probe` 只在单测编译；[`LUMICRAFT_C32_CRASH_POINT`](../../../crates/lumicraft-service/src/export_exec.rs#L18) 由集成子进程设置，正常无开关时为空操作，搬成 `#[cfg(test)]` 反而会失效；既有阶段/分配观测要留在实际执行点，不能用几何估算代替（[`c31_t01_baseline`](../../../crates/lumicraft-core/examples/c31_t01_baseline.rs#L1) 本身只算足迹）。

**最小改法。** 给 SC-04/T05 的同一份候选表补 `入口/编译边界/触发条件/预期输出/最小复跑命令`。单测探针复跑 `cargo test -p lumicraft-core --lib synthetic_probe` 及受影响的服务屏障；集成钩子复跑 `c32_publish_journal` 的两个崩溃点和无注入发布正例。保留 Cargo example 名和归档的独立探针路径；例如单跑 `cargo run --locked -p lumicraft-core --release --example c31_t01_baseline -- 641 479 120` 核对 JSON，macOS 用原命令编译被触及的独立探针；需样片的通过隔离目录运行或如实记未测。不要覆写归档输出、新增生产开关或用派生计划数据替代真实计费/阶段信号。

作者按工作流在 `review-response.md` 逐条回应，把最小改法落回相应设计、场景和任务（不另造验收主题）；复审通过、用户授权后再实施。此结论只针对本 Change 的 Rust 和工程验证，不替代其他审阅或发布放行。

## 复核结论（2026-12-11）

**Rust／工程验证范围放行，无剩余实质阻断。** 对照作者回应与 D2–D5、SC-02～SC-04、T01/T03–T06，SC-R01～SC-R06 均已落实：同构建独立参考、跨 Release 读回和实际块访问分开取证；私有边界、存档事务及帧/批票租约均有可区分的判据；测试发现、精确命中和探针实跑均有对应任务。此次仅放行修订后的提案，实施仍须用户授权；不代签 SC-01、产品评审或实施验收。
