# C20 · 独立技术审阅（首轮）

**结论：需修订后复核，不建议按初稿开工。** 读完接手规则、开发流程及六份初稿，按关键调用链静态核对。以下为技术契约与证据缺口，不是实现验收结果。建议并入现有设计、任务与 C20-01～04，不新增验收主题、真实样片或真机出片，不重验 C31/C32 全矩阵。未运行测试。

## C20-R01 · 阻塞：合成后的 O 块缺少可复用的真实区域入口，并排比较的两次编译不对称

- **证据**：[D2/D3](design.md#L9-L33)规定实际 C19 合成之后才施加效果，准确区域和比较也走同一块链。但 [`execute_composed_plan`](../../../crates/lumicraft-core/src/exec.rs#L541-L619) 即使收到 `Region` 也先渲染、合成整幅 O，再裁出窗口；主体裁切还克隆整个 S 工作图。[`execute_composed_band`](../../../crates/lumicraft-core/src/exec.rs#L722-L793) 同样按带克隆整幅 S；[`compose_stack_on_o_band`](../../../crates/lumicraft-core/src/composition.rs#L779-L845) 只支持全宽及 Y 偏移，不能直接喂有 X 偏移的 halo 块。另一个真实分支是[并排比较](../../../crates/lumicraft-service/src/compare_flow.rs#L247-L285)：它先用 `compile_with_auto_masks` 算预期 ID，再交给[会解析 C19 合成、并核对计划 ID 的 `render`](../../../crates/lumicraft-service/src/lib.rs#L1588-L1624)。有生效 C19 绑定时，两边配方/ID 不同。现有 C20-02 的「合成输入」可以仅是人工图案，不保证生效的图层栈或比较入口被执行。
- **最小改法**：D3/T04 明确 C20 生效时的效果前生产者接受完整 O 尺寸和全局 `(x,y,w,h)`（含 halo）；在实际 S 读集上应用主体 alpha，再按全局 O 坐标合成，不把现有整图合成当每块的前缀。比较每侧用与执行相同的已核验绑定编译、消费同一配方，不能只放松 ID 校验。C20-02 让同一合成夹具真正启用小型 C19 栈（亮层/透明边跨块），取一个并排侧的正式服务帧与其同目标参考核对，不另加 GUI 串测。
- **结论**：阻塞。否则可用无栈夹具通过，但真实合成区域以整幅计算，或合成方案比较直接拒帧。

## C20-R02 · 阻塞：准确 Fit 与限长交付现在走不同分派，须闭合有界取样和预算缩档

- **证据**：主预览 [`render_with`](../../../crates/lumicraft-service/src/lib.rs#L1625-L1660) 优先给形变 Fit 走专路，其他 Fit 被[现有块执行器](../../../crates/lumicraft-service/src/lib.rs#L1913-L1922)排除；正式冻结票的 [`Fit2048`](../../../crates/lumicraft-service/src/export_exec.rs#L354-L383)另有相同分叉。Original 则走[行带执行](../../../crates/lumicraft-service/src/export_exec.rs#L598-L629)，现有选带[只在有形变时](../../../crates/lumicraft-service/src/export_exec.rs#L457-L482)按实际足迹选档。不能由「Fit 反查 O 后流式消费」推定这些正式分支都会命中、也不能只用目标块字节估算实际峰值。Core 现有 [`fit_source_units`](../../../crates/lumicraft-core/src/exec.rs#L1478-L1504) 特意在垂直拆分时保留同一输出点的累加顺序；简单地按预算档遍历矩形 O 块会改变浮点分组，滤波名称相同不等于一致。
- **最小改法**：D3/T04–T05 明确先分派生效 C20，再按既有 O 取样相位/预乘权重消费同一 O 生产者（包括形变叠加、正式 Fit2048 和两条 Original 编码链）；无有效 C20 才保留旧路。选择档位时对目标累加/分带、同刻持有的出块、扩张读集及前序/效果暂存一起预租，明确同一输出点的累加次序不依赖预算档。C20-02 用原夹具把预算步骤改为「默认可用 → 默认放不下、可缩档且与同目标参考一致 → 最小档拒绝」，并让 Fit 腿实际经过 `execute_frozen` 的 Fit2048 分派（可在同一数值夹具核对生产出口，勿用直接 Core 调用代签）。
- **结论**：阻塞。只有正常档和拒绝档不能证明预算受压仍能准确推进，也不能证明限长导出未绕过 C20。

## C20-R03 · 高：已有缓存里的 `prefix` 是键依赖，不是效果前 O 块；须验证 halo 内编辑导致失效

- **证据**：[`render_tiled_leased`](../../../crates/lumicraft-service/src/lib.rs#L1971-L2010) 构造 `upstream` 只是为 `target` 键提供依赖，实际读/写的是最终目标块（[未命中执行与回填](../../../crates/lumicraft-service/src/lib.rs#L2045-L2057)）。[`target_dependencies`](../../../crates/lumicraft-core/src/tiles.rs#L563-L610) 的局部/自动蒙版/美妆/形变贡献目前按该核心块反查，未含 C20 的 O halo；只在亮度场读取上扩张、键仍用核心块时，相邻亮源被一笔局部调整改掉仍可能命中旧辉光。另有[配方规范串](../../../crates/lumicraft-core/src/plan/recipe.rs#L300-L324)把核验后的合成绑定追加到整票身份，但没有等价地追加到现有 `canonical_no_local`；新前缀不能把这个串直接当合成读集凭证。
- **最小改法**：D3/T05 把「实际效果前 O 块」和「效果后/目标块」分成不同缓存层级的依赖，前者不含 C20 或目标采样，后者按扩张后的 O 读集纳入所读前缀的完整规范依赖（包括已核验合成绑定/素材内容与映射及回投后的局部贡献）；按同一足迹供键、执行、预算。C20-02 在已有暖态计数后，用同一亮源增加一次「只改核心块之外、halo 之内」的局部贡献，断言受影响后缀重算、像素向参考变化；辉光强度腿明确看实际 O 前缀命中而非总缓存命中或显影命中。
- **结论**：需修订。只证明强度变化不重显影，不能排除实际 O 前缀重跑或跨块复用旧像素。

## C20-R04 · 阻塞：坏段冷开后会变成正常基线快照，严格读档本身堵不住出票

- **证据**：[档案解析](../../../crates/lumicraft-service/src/archive.rs#L1317-L1349)先核对版本组、行/JSON schema 和配对，[现行文档解析](../../../crates/lumicraft-core/src/document.rs#L1245-L1257)再核对字段与实际 schema。新增 C20 未知版本若仅走通常 `Lookup::Incompatible`，[恢复](../../../crates/lumicraft-service/src/session_flow.rs#L435-L455)建立 revision 0、空方案身份的基线，[坏档分支](../../../crates/lumicraft-service/src/session_flow.rs#L492-L499)只要求封档；[激活](../../../crates/lumicraft-service/src/session_flow.rs#L197-L234)仍把基线设为 `committed`。于是兼容单张可拿到一份正常快照（[`submit_export`](../../../crates/lumicraft-service/src/lib.rs#L1378-L1405)），正式当前图也可能通过 `no_record` 身份核对（[`verify_current_identity`](../../../crates/lumicraft-service/src/batch_export.rs#L346-L373)）；Selected 当前行同样[取当前文档](../../../crates/lumicraft-service/src/batch_export/accept.rs#L557-L568)。只从非当前坏档测一次批失败，覆盖不到这个静默中性出片口。
- **最小改法**：D1/D4、T02/T08 写清校验必须在中性归一之前；明确新持久 schema/engine 与旧槽共存优先级、段版本独立解释、全旁路不改变显影/前缀身份。坏段的不可交付原因须活过会话恢复（可保留诊断/只读预览），正式接纳不能把它当 `Fresh/noRecord`。C20-04 在现有坏档分支上真的冷开该档，走一次当前图拒绝；其它同源接纳边界用探针确认同样不可出票，不加失败编码。中性对照沿用已有腿，至少让全旁路自定义值携带新持久标签，以确证上游键不被该标签污染（[`imaging_engine`/`canonical_develop`](../../../crates/lumicraft-core/src/plan.rs#L623-L642)）。
- **结论**：阻塞。非法明示设置可能丢失后仍发布一张成功的基线成片，直接违反 C20-04。

## C20-R05 · 阻塞：预设试用会合并类型化项，正式应用却只重放 C05 标量项

- **证据**：桌面 [`prod_preset_trial` / `prod_preset_apply`](../../../apps/desktop/src-tauri/src/production/presets.rs#L183-L238) 走两条既有服务方法。[`trial_begin`](../../../crates/lumicraft-service/src/trial.rs#L114-L139)以 `patch::apply` 计算候选；[`trial_apply`](../../../crates/lumicraft-service/src/trial.rs#L283-L324)却调用 [`patches_of`](../../../crates/lumicraft-service/src/trial.rs#L41-L55)，后者只遍历 `entries`、生成 `EditPatch::Global`。直接扩 `AdjustmentPatch`/`patch::apply` 能让颗粒显示在试用，点应用却不入确认；[`project`](../../../crates/lumicraft-service/src/trial.rs#L57-L77) 显式选项时也会重建纯 v1。同步和命名保存目前[各自捕获](../../../crates/lumicraft-service/src/sync.rs#L399-L415)，[两处](../../../crates/lumicraft-service/src/preset_flow.rs#L45-L62)还都把 `select_keys` 的所有错误降为无标量项，混选时可能无提示吞掉请求中的坏项。
- **最小改法**：D4/T07 明列一套类型化选择/投影/合并用于保存、试用、正式应用、同步；只把合法的空标量子集视为正常，无效或重复项拒绝整次操作。应用在现有令牌/确切基线检查内一次发布与试用同语义的完整文档、走原撤销与保存，并保留未选槽。C20-03 的既有定向组中用一次 C20+C05+LUT 混选走真实试用/应用接缝，核对同一投影、未选项与确认/取消状态；真机仍按原稿只试颗粒预设、只出一张。
- **结论**：阻塞。补丁序列化和同步单测都过，也不能证明桌面点「应用」提交了试用看到的值。

## C20-R06 · 高：同票重试应区分在办冻结与终态重取，且验到退役移交

- **证据**：[D4](design.md#L35-L39) 用一句「重试仍用……已冻结的资源／源绑定」概括两种生命周期。实际[在办重试](../../../crates/lumicraft-service/src/batch_export/retry.rs#L126-L164)保持原票，只重验原片等；[终态收尾](../../../crates/lumicraft-service/src/batch_export/retry.rs#L407-L447)则清掉在办票、释放资源，只保留轻量约束（含 `snapshot`）。[终态重试](../../../crates/lumicraft-service/src/batch_export/retry.rs#L224-L280)用原快照重取经验证的附件并复核原 `plan_id`，而不是继续持有原对象。当前 C20-04 的单次重试没有指定走哪支；在办测试可通过而漏掉退役后丢版本/设置。
- **最小改法**：D4/T08 写明 C11 的 `ExportTicket → RetiredTicket → 重建票 → FrozenExport` 仍只从原快照及绑定约束重取等价资源，不延长租约、不读活态方案、更不能从试用值或资源定位重算种子；兼容单张只查自身的 `ExportTask` 接纳到执行，不要求有 C11 同票重试。C20-04 唯一一次重试选「明确未发布、可重试、已退役」的 C11 项，在改活态后走正式终态入口并读回；其余入口仍只看接纳到执行探针，不增编码次数，也不把发布待核对当可重试。
- **结论**：需修订。无须发明新冻结协议或过夜持有资源；要让原票跨退役的承诺有证据。

## 复核 · C20-R01～R06

**最终技术结论：六项均在提案层关闭，无残留阻塞；从本轮技术审阅范围看，可提交提案。** 逐条核对作者回应和实际修订后的设计、任务及增量 spec；以下不代表功能已实现、验收通过或已获开工授权。未运行测试。

| 意见 | 状态 | 复核依据 |
| --- | --- | --- |
| C20-R01 | 关闭 | [D3](design.md#L31-L32)要求带全局 X/Y 的 O 矩形、实际 S 读集内的主体裁切，并禁止逐块借用整图合成；并排预期 ID 和执行必须使用同一核验绑定。[T04](tasks.md#L8) 和 [C20-02](specs/macos-image-pipeline/spec.md#L11-L13) 落到真正启用的 C19 栈与正式服务并排侧，不再能以人工图案或绕开计划核对来代签。 |
| C20-R02 | 关闭 | [D3](design.md#L32-L34)及 [T04–T05](tasks.md#L8-L9) 锁定 C20 优先分派、正式 Fit2048、Original PNG／JPEG 编码前分带、分配前峰值计费和固定累加顺序。[C20-02](specs/macos-image-pipeline/spec.md#L11-L13) 的 O 长边超过 2048，实际经过冻结执行接缝，并区分默认、较小档同结果、最小档拒绝。实施取证时可把现有分档腿直接放在真正缩小的 Fit 目标上，避免只在 100% 腿证明缩档不改像素；不另加验收腿。 |
| C20-R03 | 关闭 | [D3](design.md#L33)明确实际读写的 O 前缀缓存、不含 C20/目标采样，后缀按扩张读集取前缀规范依赖，核验合成/覆盖/回投贡献纳入同一足迹。[T05](tasks.md#L9)及 [C20-02](specs/macos-image-pipeline/spec.md#L14) 同时要求只改强度的实际前缀命中，以及核心外、halo 内局部贡献变化引起的后缀失效和核心像素变化。 |
| C20-R04 | 关闭 | [D1](design.md#L5-L6)明确 schema 12／engine `0.13.0` 的持久优先级、先严格验证后归一，以及新标签不得参与显影/前缀身份。[D4](design.md#L41)和 [T02／T08](tasks.md#L6)把坏档不可交付身份保留到出票边界；[C20-04](specs/macos-image-pipeline/spec.md#L22-L24) 实际冷开全关未知版本并要求当前图拒绝出票，另查兼容和批量接缝，同时用带新标签的合法全旁路验证像素、显影键和前缀依赖等价。 |
| C20-R05 | 关闭 | [D4](design.md#L38-L40)和 [T07](tasks.md#L11) 让同一类型化选择/投影/合并贯穿保存、试用、应用与同步；应用在令牌和确切基线校验内一次提交完整合并文档，非法/重复选择整次拒绝。[C20-03 混选](specs/sync-and-presets/spec.md#L14) 穿过真实试用与正式应用，比较 C20＋C05＋LUT 合并结果和确认次数，另查未选槽及取消不写；不把单独的补丁应用测试当作正式确认。 |
| C20-R06 | 关闭 | [D4](design.md#L41)和 [T08](tasks.md#L12) 区分在办原票、退役释放后按原快照及内容约束重建并核对原计划，以及兼容单张自身的 `ExportTask`。[C20-04](specs/macos-image-pipeline/spec.md#L23-L24) 唯一一次发布读回明确在活态已改、失败明确未发布且原票已退役后，经正式终态重试取得；不延长原租约、不把待核对发布当可重试。 |
