# BR03 · 独立提案审阅

**结论：有条件立项的源码依据成立，但当前稿阻挡开工。** BR03-R03～R05 是 P1：当前确认状态与分析失效必须原子更新；已取出的蒙版也必须在消费时重新校验；新增工作图获取路径的内存上限目前不能由现有租约保证。P2 可在原任务和原验收主题内修订，不需要扩大产品范围。本文是静态提案审阅，不是结构校验、实施授权或验收通过记录。

## BR03-R01｜通过 · 独立立项有实际消费者和源码缺口

**依据：** [V2 change plan §3 BR03、§4 C14/C18](../../../docs/engineering/2026-12-06-macos-v2-change-plan.md#L71-L99)（C18 另见 [L128–135](../../../docs/engineering/2026-12-06-macos-v2-change-plan.md#L128-L135)）；[proposal §为什么单独立项](proposal.md#L3-L11)；[core `local.rs`：几何与局部编译](../../../crates/lumicraft-core/src/local.rs#L634-L730)；[service `lib.rs`：现有预览捕获与门](../../../crates/lumicraft-service/src/lib.rs#L1597-L1625)；[BR01 交接](../archive/2026-12-06-preserve-v1-imaging-plan/HANDOFF.md#L12-L16)。

C14 选中某个人、C18 选中主体／天空，最终都需要把采样覆盖度交给局部调整。`LocalOps::compile` 只接文档中的三种几何；把软蒙版改写成画笔不仅丢掉结果与实际输入的绑定，也不能保证保留样点权重。现有预览门依赖视口和账本渲染代次，不能充当分析复用键。BR01 已提供共用编译接缝，但没有补这两项缺口。本轮用单个软蒙版、单个局部曝光消费者同时证明这两个接缝，足以满足条件立项的技术前提；不必先选定真实供应者，也不能据此宣称 C14/C18 产品验收通过。

## BR03-R02｜通过 · 任务量与验收编排符合精简口径

**依据：** [proposal 范围及预算](proposal.md#L13-L21)、[tasks T01–T12](tasks.md#L5-L27)、[delta spec BR03-01～04](specs/analysis-results/spec.md#L5-L39)、[workflow 编写原则与精简验收](../../../docs/development/workflow.md#L15-L40)。

共 **12 项任务、4 个验收主题**，唯一判据在 delta spec；任务和未来验收摘要只引用编号，没有第二张矩阵。计划给出单人时间和 token 预算、超支停下重估，以及定点复用旧夹具、最终跑门禁的安排。不应为了本轮审阅另建 RAW／GUI／编码矩阵或增加用户代测任务；以下补证均落到现有主题。

## BR03-R03｜P1（阻挡）· 接纳代次要跟账本真变更一起推进，不能挂在 `committed` 镜像

**依据：** [D1](design.md#L3-L7)、[D4](design.md#L21-L25)、[T06/T07](tasks.md#L18-L20)、[BR03-02](specs/analysis-results/spec.md#L14-L21)。服务的 [切图 `accept`](../../../crates/lumicraft-service/src/lib.rs#L487-L521) 在同一把 `state` 锁内装入 `session`、`ledger`、`activation_id`，同时把 `committed` 置空；[普通 `commit`／`publish_committed`](../../../crates/lumicraft-service/src/lib.rs#L1296-L1339) 先在锁内改账本，释放锁后才另行捕获并更新 `committed`。[手势确认](../../../crates/lumicraft-service/src/lib.rs#L887-L907)、[意图确认](../../../crates/lumicraft-service/src/lib.rs#L978-L1003)、[撤销／重做](../../../crates/lumicraft-service/src/lib.rs#L1032-L1070)也先改账本；[预设 `trial_apply`](../../../crates/lumicraft-service/src/trial.rs#L293-L327) 走自己的提交路径。

“确认快照／权威更新点”需要落到这些实际入口。若从镜像取 K 或在 `publish_committed` 才失效，账本已到 K′ 时仍有窗口安装 K 的成功或错误；仅在新分析请求或回执时比较键，也抓不到无新请求的 K→K′→K。**修订要求：** 指定以同锁捕获的 `session + ledger.confirmed()` 为准（包含刚打开且无 `committed` 的照片），在 `accept` 和所有有效确认写点用同一口径比较前后真实上游，原子推进分析代次并清除可见结果／当前错误；不把草稿、视口或普通修订号变成失效依据。登记时可取已核验源的预期 S 尺寸（[方向后的 `effective_size`](../../../crates/lumicraft-io/src/decode.rs#L174-L195)），锁外取得工作图后必须核对实际尺寸，不符就失败，不能把结果改挂到新键。说明供应者规格若能在激活内替换，其权威变更如何作废旧票，而非把“忙”当作失效。BR03-02 的现有屏障至少应区分账本写点与后续发布，并覆盖一个绕过普通 `commit` 的真上游变化路径。

## BR03-R04｜P1（阻挡）· 就绪结果的旧引用不能凭同键进入当前帧；核对实际消费输入

**依据：** [D1：接纳票与结果分开](design.md#L5-L7)、[D3：绑定与预览门](design.md#L15-L19)、[BR03-02](specs/analysis-results/spec.md#L16-L21)；[现有预览用草稿／试用及观察快照](../../../crates/lumicraft-service/src/lib.rs#L1597-L1619)、[预览门的入队判断](../../../crates/lumicraft-service/src/preview.rs#L268-L305)。

当前验收覆盖了**未返回的**工作跨 ABA，以及结果发布后**不同键**不匹配，却没有要求在 A→B→A 或 K→K′→K 后拒绝**先前已取出的**同键引用。服务清空就绪槽并不能收回 `Arc`；若旧引用在切回后套上新预览上下文，core 的源／键核对和现有帧门都可能放过它。另外，分析来自确认态，但当前帧可能消费尚未确认的新全局 EV、试用或观察快照；两个由同一调用者转交的“期望键”和结果键相等，不证明蒙版匹配这张帧的工作图。

**修订要求：** 在服务内把当前就绪结果的激活／分析代次校验与消费计划（或预览票）的捕获放在同一接纳边界；渲染仍走原帧门，core 不认识服务代次。由计划实际捕获的源、显影身份、S 尺寸及所请求的类型／规格核对绑定，不匹配则拒绝显式依赖，不暗用中性结果。把“已取出、ABA 后同键重交”和“确认键未变、消费帧上游已变”放进 BR03-02 现有场景；后者只拒绝该次消费，不必把确认输入的分析发起第二次。

## BR03-R05｜P1（阻挡）· 请求数上限不能替代分配前的字节上限

**依据：** [D1 的输入及实际结果尺寸](design.md#L5-L7)、[D4 的租约和单槽](design.md#L21-L25)、[T08](tasks.md#L20)、[BR03-03](specs/analysis-results/spec.md#L23-L30)；[service `working_for` 冷路径](../../../crates/lumicraft-service/src/lib.rs#L2266-L2313)、[`WorkCache::insert` 的持有租约](../../../crates/lumicraft-service/src/cache.rs#L94-L123)。

`working_for` 命中时确实返回带租约的 `Arc<CachedImage>`；冷路径却在解码前 `drop(try_acquire(Work, needed)?)`，工作图分配完成后才在 `insert` 再拿租约。新分析槽不限制并发预览／导出使用同一 Work 池，冷解码期间别的消费者可以占用刚归还的额度，事后拒绝不等于分配前受限。蒙版亦有同类问题：D1 允许返回的实际尺寸到结果端才知道，D4 未说明如何阻止供应者先分配完整结果再供服务核价。一个在途请求仍可产生未受限的分配。

**修订要求：** T08 写明 BR03 冷取工作图的连续预留和移交方式，或明确等价的有界限制；不要求本轮做通用缓存调度或平台推理记账。合成供应者用可预核算的声明尺寸／上限或服务提供的有界缓冲，校验乘积、样点和字节后先租后分配，额外规范化副本若有则共同计峰值。蒙版样点与租约须经结果、计划、执行持有到同一个最后引用；同键合并也不能追加无界等待者。沿 BR03-03 指定可观测的低额度与屏障检查：冷工作图／蒙版在分配前拒绝、旧任务真实占位到退出、结果失效后仍被计划持有时不提前释放，释放后可重试。

## BR03-R06｜P2 · 坐标规则成立，补齐像素参考的取值层和比较口径

**依据：** [D2/D3](design.md#L9-L19)、[BR03-01](specs/analysis-results/spec.md#L5-L12)、[T02/T04/T09](tasks.md#L7-L24)；[V1 S/B/G/O 和像素中心](../../../crates/lumicraft-core/src/geometry.rs#L1-L15)、[局部指数／增益](../../../crates/lumicraft-core/src/local.rs#L739-L768)、[构图后的反投及 alpha 取样](../../../crates/lumicraft-core/src/exec.rs#L850-L881)、[Fit 取样顺序](../../../crates/lumicraft-core/src/exec.rs#L983-L1064)、[C05 同二进制自比交接](../archive/2026-12-03-deliver-basic-adjustments/HANDOFF.md#L24-L28)。

格边半开矩形、左上原点、独立轴尺度、中心偏移和矩形内钳边双线性，足以定义 S 取权重。BR03-01 的“矩形外不施加局部效果”需明确是 **S 像素中心**的断言，不是构图后的 O 像素断言：细转或 Fit 的 tap 可以跨蒙版边，合法结果可以混到邻近像素。把独立参考固定为先对 S 样点按既有 `2^(EV × weight)` 施加局部曝光（不改该样点 alpha），再按原构图与缩小规则采样。用同一夹具选不同的 x/y 缩放比，明确哪组 S 中心检查矩形内、矩形外和内侧钳边，哪组输出检查混边及变化的半透明 alpha；独立参考预先给出期望值及精度／量化比较规则，不用待验函数生成期望。Region vs Full 继续要求同执行上下文 RGBA8 精确一致，Fit 不与 1:1 逐像素硬比。若同一夹具只跑叠加细转，建议留一个无构图角的仅蒙版控制点，防止新增依赖被直取／中性快路跳过（[`execute_with`](../../../crates/lumicraft-core/src/exec.rs#L539-L624)）；无需另立主题或矩阵。

## BR03-R07｜P2 · 同一带绑定计划的 `plan_id` 也必须区分蒙版内容

**依据：** [D3](design.md#L15-L19)、[BR03-01 的身份断言](specs/analysis-results/spec.md#L9-L12)；[`RenderPlan::compile_with_inputs`](../../../crates/lumicraft-core/src/plan.rs#L994-L1018) 目前分别用 `snapshot.imaging_id()` 和 `snapshot.canonical() + target` 生成两种身份，[服务执行还会复核预期 `plan_id`](../../../crates/lumicraft-service/src/lib.rs#L2193-L2207)。

草案要求内容变更改变成像身份，但未明确验证同目标下的计划身份。蒙版不入快照，只改 `imaging_id` 会让同目标的两张不同效果计划保留相同 `plan_id`。应写明扩展同一份编译用规范输入，绑定的内容／映射及局部值同时进入两种身份；换目标只改 `plan_id`，换实际内容则两者都变，`develop_key` 不变。无绑定完整沿用旧身份，接纳代次不混入像素身份。把该断言补在 BR03-01 即可，不改存档。

## BR03-R08｜P2 · 确定可运行的测试接线，并列出不接正式导出的边界

**依据：** [proposal 的不做项](proposal.md#L13-L19)、[D3](design.md#L15-L19)、[T05/T07/T09/T12](tasks.md#L14-L27)；[BR01 core 私有测试探针](../../../crates/lumicraft-core/src/plan.rs#L1028-L1038)、[BR02 service 的普通 `pub` 测试注入](../../../crates/lumicraft-service/src/lib.rs#L343-L352)、[C11 正式批票字段与绑定](../../../crates/lumicraft-service/src/batch_export.rs#L78-L95)（另见 [批接纳 L382–402](../../../crates/lumicraft-service/src/batch_export.rs#L382-L402)和[冻结出片执行](../../../crates/lumicraft-service/src/lib.rs#L1902-L1938)）。

分层方向正确：core 只验证不可变规范蒙版、编译和取权重，service 才捕获实际输入、管代次、仲裁和预算；平台对象不进 core。Full/分带作为 CPU 对照，不是导出冻结证明。还需在 D3/T09 选定一条实际可由门禁运行的服务→core 测试接线：BR01 私有 `cfg(test)` 探针不能被 service 的依赖构建调用；照搬 BR02 名带 `_for_test` 的常编译 setter 又不等于合成供应者只在测试构建可装入。可把合成供应者与注入放在 service 内部测试，调用不识别供应者的 core 编译接缝；若用专门测试构建开关，注明门禁如何覆盖且产品构建不启用。说明正式单张和 C11 批票／BR02 冻结均不查询分析就绪槽、不携带蒙版、不等待分析；用 BR03-04 的无依赖证据和接线检查闭合，不要求新增出片测试矩阵。正式确认、存档、重开和有蒙版出片仍由首个实际消费 Change 定义。

## 复审结论 · 2026-12-06

**R03–R08 均关闭，解除提案阻挡，无剩余 P1。** 本轮只核对这六条修订；仍为 12 项任务、4 个验收主题。放行仅指提案审阅，实施仍须用户授权，场景尚未执行。

- **BR03-R03（P1）关闭：** [D1](design.md#L3-L7) 明确同锁从 `session + ledger.confirmed()` 捕获，并在[权威写点](design.md#L21-L23)同步失效，不等 `committed` 发布；[BR03-02](specs/analysis-results/spec.md#L18-L21) 卡住镜像尚未发布的窗口，并经撤销验证输入回退。
- **BR03-R04（P1）关闭：** [D3／D4](design.md#L15-L25) 在同一状态边界复核绑定代次并捕获实际消费快照，入队及接帧再验代次；[BR03-02](specs/analysis-results/spec.md#L18-L21) 同时覆盖两类 ABA、取出旧绑定后同键重交，以及上游草稿不同但确认态仍可复用。
- **BR03-R05（P1）关闭：** [D4](design.md#L27)／[T08](tasks.md#L20) 明确冷工作图的 `Work` 租约在分配前取得并直接移交缓存或非驻留持有者；合成供应者先报尺寸，由服务核算、先租后分配，供应者只填有界缓冲。[BR03-03](specs/analysis-results/spec.md#L27-L30) 验证并发方不能占用预留额度，失效任务仍占在途位，计划仍持有时不提前退租。
- **BR03-R06（P2）关闭：** [T02](tasks.md#L9) 与 [BR03-01](specs/analysis-results/spec.md#L9-L12) 区分 S 中心权重与构图混边，固定比较口径，并保留零角对照。
- **BR03-R07（P2）关闭：** [D3](design.md#L15-L17) 与 [BR03-01](specs/analysis-results/spec.md#L9-L12) 要求同目标换蒙版时两个身份都变，显影键不变。
- **BR03-R08（P2）关闭：** [D3](design.md#L19) 选定默认门禁可运行的 service 内部测试，经 core 窄接口消费；[T11](tasks.md#L26)／[BR03-04](specs/analysis-results/spec.md#L36-L39) 保持正式单张、批票不等待、不绑定分析。
