# UI03 · 独立审阅 A（数据契约／正式入口）

**2026-12-11 · 首轮不放行。** 对照 `8df9408` 的生产入口、主规范和工作树草案，范围为 D2–D4、UI03-02～04；这里记录的是源码与契约缺口，不是实机失败报告。阻塞：**UI03-R01～R03、UI03-R05～R07**；另有两项 P2。优先修订现有 D2–D4、T04/T05/T07–T10 和对应场景，不新增任务或验收主题。

## UI03-R01 · P1 · 同步必须绑定实际来源，并明确接纳时点

**证据与后果：** [`prod_sync_begin`](../../../apps/desktop/src-tauri/src/production/presets.rs#L273) 直接收兼容 `SyncRequest`；[`sync_begin_inner`](../../../crates/lumicraft-service/src/sync.rs#L173) 校验组、激活及数值修订，却没有比较 `group.current` 和 `sourcePhotoId`。用 A 的有效上下文、把来源 ID 误填 B 时，实际从 A 取补丁，排除的却是 B，目标里甚至可留下 A。空来源方案凭据在 [`expected_variant_matches`](../../../crates/lumicraft-service/src/variant_flow.rs#L471) 被当作兼容放行；`SyncRequest` 没有源修订标识。另，捕获补丁后还要验资源、排空普通写，再装批位（[`sync.rs:215–292`](../../../crates/lumicraft-service/src/sync.rs#L215)）；换图门不等于锁住账本确认（[`lib.rs:1561`](../../../crates/lumicraft-service/src/lib.rs#L1561)）。若接纳前推进源修订，现设计没有写出以哪一道为准。[C26-03](../../specs/photo-edit-variants/spec.md#scenario-c26-03-原清单条件写入确切出票与正式同票重试) 要求来源过期重确认；C10 又要求接纳后续编不影响已冻补丁。

**最小修订：** D2/T05 固定正式 IPC 的来源确认（组、实际当前照片及绑定、激活、编辑上下文、方案、数值修订及对应修订标识；合法未首存用明确分支，缺参不是通配）。在装批位时做最后一次短锁重验，不跨资源校验或保存等待持状态锁。装入前来源变化拒绝且不占目标，装入后只消费冻结补丁。UI03-02 的定向夹具复用一场源头推进屏障及来源照片错配断言；不用真机复造竞态。

## UI03-R02 · P1 · 确切目标头须原样进写事务，不能只在预查／准备比较

**证据与后果：** [`SyncTargetChoice`/`SyncTarget`](../../../crates/lumicraft-service/src/sync.rs#L42) 没有确认绑定或 `revisionToken`；接纳按组遍历找第一条 choice，缺行补空、越组和重复可被过滤（[`sync.rs:232–249`](../../../crates/lumicraft-service/src/sync.rs#L232)）。准备按届时路径得出的绑定查询，仅比较数值修订（[`sync.rs:419–452`](../../../crates/lumicraft-service/src/sync.rs#L419)）；提交复验的是**准备时**原片，并向档库只传 `Option<u64>`（[`sync.rs:495–517`](../../../crates/lumicraft-service/src/sync.rs#L495)）。事务 UPDATE 也没比 token，空方案分支甚至不限制方案 ID，更新后的行号查询不带方案约束（[`archive/variants.rs:827–869`](../../../crates/lumicraft-service/src/archive/variants.rs#L827)）。因此，同数字但不同身份的头在准备后出现，单靠改 IPC 或提交前另查一次仍不能兑现条件写承诺。

**最小修订：** D2/T05 明定正式请求逐图只允许一个与预查相符的选择，完整覆盖确认目标；缺项、重项、越组或夹带源为整单结构拒绝。既有目标带绑定和 `{variantId, revision, revisionToken}`，在准备和同一次写事务都核对；事务精确更新及取回同一方案行，不回读指针补值。进程内可用不暴露源路径的绑定标识。合法请求的运行期冲突只影响该项，其他项继续；旧内部调用不必改协议。UI03-02 在原 C26 屏障中用「同数字、不同 token」替换一个普通推进变体，并核验实际档与当前指针，不另铺测试矩阵。

## UI03-R03 · P1 · 「正常无档」的首次写入必须原子建立可交付的当前方案

**证据与后果：** [`sync_prepare_target`](../../../crates/lumicraft-service/src/sync.rs#L442) 对 `expected_revision=None` 会采用后来出现的档，不能把 `None` 当作「确认时明确无档」。即使补好准备门，[`save_exact_variant_in`](../../../crates/lumicraft-service/src/archive/variants.rs#L870) 的 clean 分支也会插入首个方案但不设当前指针；`ensure_source` 新行的指针是空串（[同文件 :948–968](../../../crates/lumicraft-service/src/archive/variants.rs#L948)）。普通激活可从唯一方案回退（[同文件 :987–1037](../../../crates/lumicraft-service/src/archive/variants.rs#L987)），正式所选／整组导出用严格表头，空指针明确不可用（[`archive.rs:734–763`](../../../crates/lumicraft-service/src/archive.rs#L734)）。这会产生「同步已保存，下一步出片却把它列为不可用」的断链。现 D2「不改当前指针」也没区分维护已有指针和首建初始化。

**最小修订：** D2/T05 写死 `NoRecord` 为已经确认的、没有冲突绑定或已有档的独立状态；准备和首次 INSERT 事务都核对，不以缺参、目标方案不见或同路径歧义替代。确需写入时借鉴普通首存的初始化（[`archive/variants.rs:729–735`](../../../crates/lumicraft-service/src/archive/variants.rs#L729)），在同事务建立默认方案及其唯一初始指针；无变化不建档，已有目标指针不变。UI03-02 在无档冲突夹具上加一个成功对照：变更落档后，同一目标能被现有严格清单识别为已确认方案；只读取表头，不用另做一批导出。

## UI03-R04 · P2 · 区分预查已知不可用与尚待执行验证

**证据与后果：** D2 将只读摘要＋表头查询称作区分「有效方案／正常无档／不可用」，UI03-02 要求已不可用行在确认前提示。现 [`list_variants`](../../../crates/lumicraft-service/src/archive/variants.rs#L454) 既不解释文档，又用 `filter_map(Result::ok)` 丢坏行；准确的文档版本、源类型／尺寸兼容性在 [`interpret_record_variant`](../../../crates/lumicraft-service/src/archive.rs#L1290) 判断，单靠摘要和表头不能证明「可同步」。直接把空表头当无档还会掩盖坏档。

**最小修订：** D2/T04 明定表头与指针同一只读快照，行读取错误、空／歧义指针（明确兼容的旧档例外）、已知坏图或确定失配均给出该行原因，不静默剔除、不映射成无档。写清只读预查验证到哪一步：未查正文／未完成源验证不宣称已验证可写，执行仍走原准备失败分流；不为预查全组解码。复用 UI03-02 的不可用行断言即可。

## UI03-R05 · P1 · 「当前照片」不走清单，必须单独关闭正式接纳的身份缺口

**证据与后果：** D3/UI03-03 强调重用清单核对，但 `Current` 实际另走 [`export_begin`](../../../crates/lumicraft-service/src/batch_export.rs#L328)：方案／token 缺失或空串可回退活态；[`resolve_scope`](../../../crates/lumicraft-service/src/batch_export.rs#L1788) 只验 `currentPhotoId` 在组内，不验它就是当前图。随后用该 ID 的文件名、路径组票，却取实际当前的源、确认文档及绑定（[同文件 :432–448、:563–575](../../../crates/lumicraft-service/src/batch_export.rs#L432)）。实际可能误接纳后才失败；两个不同路径的原片字节相同则不能指望摘要复验拦住错误名称／范围。当前分支验身份后直到装批位未复验（[同文件 :612–628](../../../crates/lumicraft-service/src/batch_export.rs#L612)）；所选／整组已有末端短锁（[同文件 :997–1025](../../../crates/lumicraft-service/src/batch_export.rs#L997)）。[主规范 C11-02/C26-03](../../specs/export-workflow/spec.md) 要求确切确认，陈旧提交不接纳。

**最小修订：** D3/T07 列出 `prod_export_begin(Current)` 的正式身份及接纳门：请求只能用展示时的实际当前照片、绑定、激活、方案及确切确认；合法未首存显式区分，不把缺凭据变成默认活态。身份在装批前失效则不立批，装批后才允许编辑并保持旧票。正式面板只提交选定目录、不填文件覆盖字段；继续复用清单路径及独立兼容 `prod_export`，不建第二条出片链。UI03-03 定向断言用错当前 ID／陈旧身份走一次实际服务门，正常当前可接纳沿用 C26 夹具；不用加当前范围真机出片。

## UI03-R06 · P1 · 重试的原失败尝试和可派工资格都要在服务端兑现

**证据与后果：** D4 写了携带尝试号，但 [UI03-04](specs/export-workflow/spec.md#scenario-ui03-04-切图续修回看原批并只操作明确失败项) 当前只验前端派单，不能证明在复查后、IPC 接纳前失败已换代时拒绝旧请求。[`prod_export_retry`](../../../apps/desktop/src-tauri/src/production/export.rs#L299) 不收预期尝试；服务两条分支锁外前后只比较**这次调用读到的**尝试号（[`batch_export.rs:1379–1447、1458–1485、1531–1552`](../../../crates/lumicraft-service/src/batch_export.rs#L1379)）。回执也丢了 `retryable`（[同文件 :177–210](../../../crates/lumicraft-service/src/batch_export.rs#L177)）。若只将内部错误分类位透出，仍会误报资格：在办路径拒绝 `inputs` 为空，但无外部资源是合法空输入（[`lib.rs:865–874`](../../../crates/lumicraft-service/src/lib.rs#L865)）；在办 `active.retry` 只有一个位置，未判槽满即覆盖，最后一次取槽到结案之间也可能收下无人领取的 `Pending`（[`batch_export.rs:1195–1214、1438–1447`](../../../crates/lumicraft-service/src/batch_export.rs#L1195)）。这不是 C24 要补的真故障出片，而是本次正式行操作直接会用到的错误接纳。[C32-03](../../specs/export-workflow/spec.md#scenario-c32-03-批项冻结停止与发布交界核对) 已要求槽满不吞项、仅在可派工时受理。

**最小修订：** D4/T08/T10 指定正式请求 `{batchId, photoId, expectedAttempt, targetDir}`，活动／退役两路均以调用者原尝试在初读和最终锁内比较；状态投影来自实际原票和可重试条件，不猜原因码、不用非空外部资源代表票有效。修改状态前须已取得既有工作位的可派工承诺；忙、已停且无工作者会领取、槽满或尝试不符一律拒绝不改行。沿用既有工作位、原票重验和发布逻辑。UI03-04 定向复用同一多失败夹具：假状态测试管点击归属；服务边界只补「查询仍见尝试 k、接纳已是 k+1 不改行」及在办槽满／收尾不可派工的一条定向断言，不跑故障矩阵。

## UI03-R07 · P1 · 退役重试不是新批次，不得抹掉同批其他结果或有效原票

**证据与后果：** [`retry_retired`](../../../crates/lumicraft-service/src/batch_export.rs#L1553) 沿用同一 `batchId`，却 `retain` 只剩重试行，只装一张执行票并清退役槽；[`export_finish`](../../../crates/lumicraft-service/src/batch_export.rs#L1630) 又只用这次在办的票重建退役结果。因此更新的正式状态会让原批其他已发布行消失，也丢失未点中的可重试原票。前端按名字补行或过滤迟到回执不能恢复真正的重试资格。`wire()` 又只在失败／取消态带尝试号（[同文件 :182–209](../../../crates/lumicraft-service/src/batch_export.rs#L182)），不能指望将不同查询及事件中的同一批各行仅靠 ID 拼成正确顺序。

**最小修订：** D4/T08 保留该原批的完整权威行与仍有效的其他退役票，仅让所点行换目录和尝试；重新派工仍只有所点一张，不新增队列或历史。界面取统一权威快照（通知只触发查询也可），重试启动使在途旧读取失效，拒绝旧尝试覆盖；不从文件名拼接 C32 独立发布核对，也不把该区当普通批次失败或成功。UI03-04 在同一多失败夹具加一个断言：成功接纳第二个可重试行后，已发布同行保持原结果，另一失败同行仍保有原资格，实际派工仅命中第二行。可用服务假发布／现有屏障，不代验 C24-03。

## UI03-R08 · P2 · 命令响应、接纳通知与启动失败要有单一归属规则

**证据与后果：** [`prod_export_begin`](../../../apps/desktop/src-tauri/src/production/export.rs#L194) 装批后先发 `accepted` 再起线程；若启动失败直接返回 `batch.thread`（[同文件 :272–278](../../../apps/desktop/src-tauri/src/production/export.rs#L272)）。同步同样先占目标再启动（[`presets.rs:275–293`](../../../apps/desktop/src-tauri/src/production/presets.rs#L275)、[`sync.rs:295–308`](../../../crates/lumicraft-service/src/sync.rs#L295)）。因此不能规定「命令报错即没有活动状态」；成功通知也可能先于响应、甚至终态先被查询到。当前前端在响应中直接重置面板和批次（[`export_controller.js:283–298`](../../../apps/desktop/src/export_controller.js#L283)），事件又无条件改任务提示（[同文件 :373–389](../../../apps/desktop/src/export_controller.js#L373)）。

**最小修订：** 在 D3/D4、T08 约定提交前保存不可变摘要，成功响应按发令意图关联类型＋批次 ID，旧响应仅登记真正接纳的任务，不关新草案、不盖当前保存状态或较新的批次；事件不能将终态降回「进行中」。正式启动失败应释放同 ID 的占位／目标并一致地返回未启动或明确失败，不能发已经开始的通知再留无工作者批。用 UI03-04 已计划的乱序控制器断言覆盖事件先到／旧响应晚到，启动失败用短注入检查或复用既有门禁，不启动任何真机故障族。

## 第二轮复核（2026-12-11）

**复核结论：审阅 A 放行提案。** 对照作者回应重新检查 D2–D4、UI03-02～04、T04–T10 及相关生产接缝，首轮 6 项 P1、2 项 P2 均在提案层关闭，无剩余阻断。这里的放行不等于实施授权、产品验收或 C24 放行。

| 编号 | 复核结论与落实位置 |
| --- | --- |
| UI03-R01 | **关闭。** [D2](design.md#L11)／T05 不再以激活号代替实际来源：核对当前照片、原绑定及确切确认，未首存走显式分支。验资源和等普通写不占状态锁；最终重验和装批在同一短锁，装批后只读冻结补丁。UI03-02 已要求错填来源和普通写排空后推进修订均不能装批或占目标。 |
| UI03-R02 | **关闭。** [D2](design.md#L14)／T05 将目标行形状错误与运行期单项冲突分开；绑定、方案、数值修订与修订标识均进入准备和同一写事务，更新及取回同一方案行，不借实时指针补值。UI03-02 在原写屏障覆盖同数字异标识，并查档及指针未改。 |
| UI03-R03 | **关闭。** [D2](design.md#L12)／T05 把 `NoRecord` 定义为已验绑定且同路径两表无记录；有实际变更才原子写首个默认方案及初始指针。UI03-02 对照「后来首存」和「仍无档」；后者直接读现有严格清单表头，能发现首存空指针断链，不必多导一批。 |
| UI03-R04 | **关闭。** [D2](design.md#L12)／T04 在同一只读快照取指针及表头；读取错误与确定不可用保留原因与该行，不吞成无档。尚未核验的正文及源兼容性留给正式准备，界面不把表头展示写成可写承诺。UI03-02 沿用不可用行判据即可。 |
| UI03-R05 | **关闭。** [D3](design.md#L20)／T07 在正式 `Current` 的装批边界核对实际照片、绑定及确切确认，缺凭据不回填，面板不传文件覆盖字段；所选／整组和兼容单张不另开路径。UI03-03 的正式服务夹具检验错当前 ID、装批前身份过期和显式未首存分支。 |
| UI03-R06 | **关闭。** [D4](design.md#L27)／T08、T10 把调用者的失败尝试传入在办／退役两路，初读和最终锁内都验；实际可派工才改状态，空外部资源不是拒绝理由。UI03-04 已把接纳前换代、槽满／收尾不可领取写成服务级「拒绝且不改行」，不再只验前端发对参数。 |
| UI03-R07 | **关闭。** [D4](design.md#L27)／T08 重试仅改所点行，完整原批结果和其他轻量原票由服务保留，不以 UI 补行替代；已终态批接受新尝试会重启有界查询，旧读取失效。UI03-04 同一多项夹具既验同行发布结果和另一失败项的原票资格仍在，也验该行由新尝试的权威状态更新。 |
| UI03-R08 | **关闭。** [D3](design.md#L21)／T08、T10 先固定发令摘要，响应按发令意图与批次 ID 归属，通知只触发权威读取；终态先到不倒退，迟到响应不关闭新草案。UI03-04 已要求注入启动失败后导出批位与同步目标不遗留占用。 |

**实现时沿用的两条边界，不增任务或验收：** T05 的正式字段校验继续遵守 [C10-01](../../specs/sync-and-presets/spec.md#scenario-c10-01-选中默认是复位未选则保留)，别把现有 [`select_keys(...).unwrap_or_default()`](../../../crates/lumicraft-service/src/sync.rs#L215) 带进严格入口，让非法字段变成无变化或只应用 LUT。T08 的工作者归属应由最终接纳分支决定，不复用 [`export_retry_with_worker` 调用前的退役快照](../../../crates/lumicraft-service/src/batch_export.rs#L1295) 来决定是否启动；在办收尾和退役恢复须统一持锁次序，不能继承现有两个方向的 `batch`／`retired_batch` 嵌套（[重取](../../../crates/lumicraft-service/src/batch_export.rs#L1531)、[结案](../../../crates/lumicraft-service/src/batch_export.rs#L1630)）。这两点分别落在既有字段拒绝和可派工边界，不需另立判据。

**边界复核：** 仍是 13 项任务、4 条验收场景；同一组输入、一条窄窗 Release 串测，服务竞态由定向夹具承担。无新增样片、无产品运行、无 Git 写操作；本轮只追加本节。真实发布故障及换目录原票出片仍归 C24-03。
