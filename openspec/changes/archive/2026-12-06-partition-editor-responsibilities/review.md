# FIX04 · 独立提案审阅（第一轮，旧稿）

**结论：赞成一次交付、按边界分组验证；旧稿不放行。** 评审对象是以 `3bc4344` 为基线、FIX04-01 写有「旧会话回包不能更新当前试用」「按原规则轮询」的首版四份草案。发现 **1 条 P1、5 条 P2**。先修订草案并回应，再按流程复核；不建议重新拆成多个 Change。本轮只做源码与提案核对，未编译、未运行测试或门禁。

## P1 · 阻断

### FIX04-R01 ｜ FIX04-01 把基线不保证的试用回包行为写成「保持现状」

[`production.js` 的 `trialTicket` / `clearTrialUi`](../../../apps/desktop/src/production.js#L3185) 递增请求号，清理时也使该号前进；但 [`startTrial`](../../../apps/desktop/src/production.js#L3446) 在发 IPC **前**取 `requestContext`，回包后仅用 `ackMatches(ack, ticket, requestContext)`，没有重读当前激活、编辑上下文、修订、意图或请求号。[`ackMatches`](../../../apps/desktop/src/style_browser.js#L53) 本身只比较回包与所给快照；旧请求的 `finally` 也无条件清掉 `trialPending`。因此，服务已经成功、前端 IPC 回包延迟，期间前端已清理、换图或启动另一请求时，旧回包仍可通过原快照校验、写令牌／试用条并触发当前图的预览；这不等于服务错误接纳旧试用，也不是已有服务屏障测试可排除的交错。`applyTrialFromUi` 在回包后也直接改页状态，故不能将“旧回执不得上屏”泛化到所有试用响应。

**要求：** 保留纯结构范围时，把 FIX04-01 的承诺拆清：验现有的发请求前推进意图、按绑定旧上下文发出无 token 取消、服务守卫及正常试用路径；把旧成功回包的前端隔离缺口显式记录，不宣称已保留该保证。若经确认要在 FIX04 内修，单列明确例外和受影响回包，用可控制顺序的 UI/IPC 桩覆盖延迟成功后取消、切换激活或开始新请求，同时断言旧 `finally` 不清新请求的 pending；不能靠固定等待或仅测纯 `ackMatches`。本轮不实施修复。

## P2 · 修订后复核

### FIX04-R02 ｜ 冻结搬迁清单，避免「其他大文件」变成开放范围

`proposal.md` 的「其他本轮大文件」无边界，D1 也未区分风格专属状态与共享 C10 项选择器。[`production.js`](../../../apps/desktop/src/production.js#L3262) 的选择弹窗、候选项和确认回调横跨同步、保存预设、换项试用；[`applyTrialFromUi`](../../../apps/desktop/src/production.js#L3521) 又要更新共享修订及预览。请固定本次的模块／命令组与待搬测试文件清单；共享选择器、会话/视图及确认修订仍由页面协调，通过窄回调进入，控制器不持有可写页面 `state`。允许在同一 Change 内分组，不牵入 C13 功能、同类文件扫尾或共享成像重构。

### FIX04-R03 ｜ 真实页面装配和导出快照要验对，不新增轮询

[`production.html`](../../../apps/desktop/src/production.html#L816) 原生加载 ESM；[`production.js`](../../../apps/desktop/src/production.js#L3706) 在 `prod_boot_hint` 与自动开图前绑定监听、设空白态，且工具／对比／离页按钮还有另一组处理器。建议保持无 DOM/IPC 的模块导入，页面显式装配，验证同目标监听相对顺序、只注册一次、普通空白启动和自动开图后可操作。C07 已记录 Release 可能嵌入旧前端资源，FIX04-01 应以**新编入模块**的正式页冒烟为证，不能由 Node import 或开发页替代。

导出实际是 [打开时捕获，原生选址返回后重核](../../../apps/desktop/src/production.js#L2965)，以及 [批次事件触发状态刷新](../../../apps/desktop/src/production.js#L3153) 和停止／重试后的查询，不是周期轮询。将验收改为：对话框挂起期间换图／改选或取消后不发 `prod_export_begin`；正常提交保持原范围、请求结构和结果刷新；切图清活动提示不等于清 `currentBatch` 或停批。C11 `current` 走 `prod_export_begin`，不要把它与仅继续保留 IPC 契约的旧单张入口混算。

### FIX04-R04 ｜ Tauri 注册必须验证函数和生成宏的路径可见性

[`generate_handler!` 在 crate 根](../../../apps/desktop/src-tauri/src/lib.rs#L556)。锁定的 `tauri-macros 2.8.0` 会沿命令路径查找同级名称宏及 wrapper，而非只解析函数；搬进子模块后，不要让只在 `production` 内可见的命令／宏，或只转发函数的路径成为注册方案。建议直接以所属模块路径注册，让模块及命令包装的可见范围覆盖 crate 根，配套请求类型可见性由真实桌面 target 和 clippy 检查；逐项对照原注册清单和原 IPC 属性、serde 字段、预览二进制 `Response`、事件与 spawn 边界，不把“编译成功”当作线协议等价。不要重复声明命令。

### FIX04-R05 ｜ 列明 workspace/preview 转移时的共享边界及定点证据

服务不能把现有事务改成统一模板：[`accept`](../../../crates/lumicraft-service/src/lib.rs#L752) 在持 `state` 时替换激活并失效分析，释放锁后才重置试用/预览及衔接保存队列；[`open_group` 与 `activate_photo`](../../../crates/lumicraft-service/src/lib.rs#L807) 有 `begin_switch` 门，`open` 不是同一入口，[`sync.rs`](../../../crates/lumicraft-service/src/sync.rs#L139) 也消费切换／排空辅助。预览需保留 [`sync_preview_generations`](../../../crates/lumicraft-service/src/lib.rs#L1613) 的账本联动、同一 gate、已发布视口、执行锁外、完成时的分析代次检查，且 `working_for`／源阶段仍与出片共用。建议在 D3 明列这些留置/共享点；FIX04-03 定点引用 `c09_workspace` 失败保留旧会话、`viewport` 同源重开、`pressure_interleave` 已在途帧丢弃、`br03_02` 旧绑定和 `frame_accounting` 释放租约。旧视口不能取票和已在途票不能画帧是不同证据；如现有夹具没交错实际激活切换与在途帧，分别记实测覆盖，不用其中一项代签另一项。

### FIX04-R06 ｜ 测试迁移和归档要能验出「没少跑」

对点名的内联模块保持原 `#[cfg(test)] mod tests;` 层级、原属性和完整过滤名；迁移前后对照受影响 target 的测试名与 `ignore` 状态，保留原集成夹具位置和历史证据（含 FIX03 未定点覆盖、真 GUI／RAW／候选包未验项）。[`scripts/check.sh`](../../../scripts/check.sh#L114) 的 JS 文件显式列举，且无 Node 时跳过；新的受控 DOM/IPC 冒烟须列入门禁或单列必跑命令。T04 应分别记录 FIX04-01～04 的证据与未测，确认桌面 target 未被跳过，再严格校验并合并增量规范、更新归档索引；本次结构验收不改判以往 Change。

## 第二轮 · 修订稿复核（含 D6）

**结论：R01–R06 的原意见在提案层面均已回应；模块批量拆分和唯一行为例外的范围成立。新增 1 条 P1（FIX04-R07，仅验收构建路径），关闭后可放行提案；实施仍须用户明确确认行为例外。** 本轮读取修订的四份草案、基线与回应，核对原提交、锁定的本机 Tauri 源码和定点夹具；未重跑 Node 反例、OpenSpec、构建或门禁。作者报告的 strict 与临时归档验证可作为文档证据，不代替产品验证。

| 原意见 | 复核结论 |
|---|---|
| R01 | **闭环。** 基线记录的三个反例分别证明取消后复活、旧 `finally` 清新 pending、晚回旧令牌覆盖新令牌；明确未跑切激活例，也未复现真实 WebView 的交付顺序。D2／T02／FIX04-05 将差异限定为 **Start 成功回执的归属与其 pending 清理**，先在原代码做前后对照，再搬迁，补切激活和有效成功例；Apply、旧错误提示、后台水位／IPC 和持久化均不在例外内。 |
| R02 | **闭环。** D1／D3–D5 限定两个控制器、五个 IPC 组、两组服务编排、七个测试块；C10 共用选项、页面修订、保存和画布事务留置，未扩大到 C13 或共享成像。 |
| R03 | **原意见闭环。** 原生 ESM、装配时点、同目标监听顺序、事件驱动刷新及选址快照分别有判据；C11 Current 与旧单张不混算。受控选址和 Release 交互分开取证。D6 的正式构建命令另见 R07。 |
| R04 | **闭环。** 静态核对基线共有 **55** 个生产命令；五组分别 4／12／4／6／14 个，共移动 40 个，15 个留根，无重叠。D3 与 T04 保留原登记次序，真实宏编译和 wire／事件／派工路径对照分别取证。 |
| R05 | **提案闭环，注意证据边界。** D4/T05 保留单张与组切换的不同门禁、同锁分析失效、同一预览门与共享工作图。`viewport` 验旧发布不能取票；[`exit_export_injection`](../../../crates/lumicraft-service/tests/exit_export_injection.rs#L97) 确实换了会话，但交回的是旧票的 `Err`，不是已经生成的 `Ok(frame)`；`pressure_interleave` 覆盖的是独立的在途／视口交错。为按 FIX04-03 字面验「换会话后交回旧在途帧」，在 T05 的现有测试里先取得 A 票和成功帧、激活 B、再交回 A 的 `Ok(frame)` 并断言未接纳、B 可出帧；无需改生产逻辑或重做历史矩阵。另，D4 的“不改变可见性”应按“不扩大对外 API”执行：`sync.rs` 仍调用 `begin_switch`，搬进兄弟模块后可用 `pub(super)` 保留原来 crate 内的可达范围。 |
| R06 | **原意见闭环。** 静态查到点名的七个原尾部 `mod tests`，T06 规定比对原过滤名和 ignored 子集；T03/T07 要求新控制器用例进门禁且实际跑 Node／桌面 target。归档不代签 FIX03 或历史真 GUI、RAW、候选包未验状态。 |

### FIX04-R07 ｜ P1 · D6 的空 target 防旧嵌入，但当前命令没有开启 Tauri 生产模式

[D6](design.md#d6--正式桌面冒烟使用独立构建和数据域) 的空 `CARGO_TARGET_DIR`、临时 identifier 和确认数据根都保留；问题只是它点名的裸 `cargo build --release -p lumicraft-desktop-proto`。[应用依赖](../../../apps/desktop/src-tauri/Cargo.toml#L14)未开 `custom-protocol`，锁定的 Tauri 2.13.0 默认特性也不含它；`tauri::is_dev()` 及 `tauri-macros` 的 `generate_context!` 用 **`custom-protocol` 特性**而不是 Cargo 的 Release profile 判定 dev。当前没有 `devUrl`，所以裸 Release 仍可能确实嵌入新 ESM 并能点通；仅查资源和 `profile=release` 识别不出这个差别，不能代签指定的正式 Tauri Release 冒烟。

**关闭条件：** D6 改用[仓库 `build:release`](../../../apps/desktop/package.json#L11) 的 `tauri build --no-bundle` 路径并传临时隔离配置，或在现有 Cargo 命令显式加 `--features tauri/custom-protocol`。T07 记录确实用生产特性构建和运行的产物、其独立数据根及新 ESM 证据；不必改永久产品配置或扩大 GUI 矩阵。此项与是否批准 R01 的行为窄修是两个独立的开工条件。

## 第三轮 · R07 关闭确认

**FIX04-R07 已关闭；提案独立审阅放行，无剩余阻断。** [D6](design.md#d6--正式桌面冒烟使用独立构建和数据域) 的实际命令已加入 `--features tauri/custom-protocol`；T07、FIX04-01 和回应均区分生产协议构建与裸 Release profile，并保留空构建目录、隔离数据根及新 ESM 取证。独立复跑离线 `cargo tree -p lumicraft-desktop-proto --features tauri/custom-protocol -e features -i tauri`，确认显示 `tauri feature "custom-protocol" (command-line)`。这是特性解析证据，不是 GUI 构建或冒烟通过。

附带核对：D3 的 55／40／15 与上一轮基线计数一致；D4 的 `begin_switch` 用 `pub(super)` 保留同 crate 内共享、不扩大对外 API；T05／FIX04-03 明确以 A 已生成的 `Ok(frame)` 在激活 B 后交回，验旧帧拒绝且 B 仍可出帧，不用旧 `Err` 代签。上述是提案闭环，不是产品验收；实施仍须用户明确确认唯一的 Start 回执／pending 行为例外。本轮只追加本段，未构建、未运行 GUI 或全量门禁。
