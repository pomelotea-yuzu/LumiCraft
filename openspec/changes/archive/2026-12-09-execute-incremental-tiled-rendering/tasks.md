# C31 · 实施任务

**16 项，均待执行。** 本提案按[工作流](../../../docs/development/workflow.md)审阅；任务只在实施获授权后执行。验收只按[增量规范](specs/macos-image-pipeline/spec.md) C31-01～04；D1–D4 见 [design.md](design.md)。预计达到 20 项或触及提案的扩项边界，先报告追加成本和选项，不自行增加任务或放宽判据。

## 实施进度（2026-12-09）

- **第二十四段 · T16 合并归档**：C31 增量并入 `macos-image-pipeline` 主规范（21 Requirement/41 Scenario，唯一 `## Requirements`），严格校验通过；T01–T16 全部勾选。见 `implementation/24`。
- **第二十三段 · T14c 完整手势 + T08 真机三腿**：当前构建 .app 补检测→确认蒙版→局部画笔修边→LUT 导入/应用→重开恢复 19/19；注入断点制造真实未应答帧，干净交付／隔离拒新帧／旧进程退出后新实例恢复 23/23。见 `implementation/23`。
- **第二十二段 · T08 未应答实例隔离闸门**：补审阅 C31-R02 要求的「完全未应答时停止新帧接纳」——服务层幂等隔离位与 `FrameQuarantined` 稳定码、两个正式帧命令入口共用门、只读 `prod_frame_gate_status`、前端 `hasPendingFrame` 区分迟到与从未应答；未 ack 不退租。Rust + JS 回归通过，全量门禁绿。见 `implementation/21`。
- **第二十一段 · T16 前置规范层级整理**：主规范 `macos-image-pipeline/spec.md` 将 C25/BR01/C30 分组标题改为非 Requirement 说明文字，移除 C30 遗留 `## ADDED Requirements` 与重复一级标题；校验后唯一 `## Requirements`、17 Requirement/37 Scenario 全保留、正文不变。未合并 C31 增量、未归档（真机项待完成）。
- **第二十段 · C31-01～04 判据对照与 T10 边界决策（T15）**：见 `implementation/20`，逐项列出四条判据的证据与状态；明确 T10 不接出片块缓存的理由（分带会物化整图、Fit 面积平均不能拼块），块复用收益集中在交互预览，出片块复用留独立 Change。
- **第十九段 · T11/T12/T13 覆盖核查**：按 T15 逐项定位现有证据并区分已覆盖/需真机——LUT 导入/prepare/rebind、人物代理、外部输入三笔 External 计费；分析结果身份、换绑失效、RAW 显影键、成片独立读回；驱逐仍持有、帧回执迟到/未应答、冻结取消账本回收、T01 大图对照。多数判据已有等价证据，不重复补测；真 RAW 轨迹与帧进程级隔离标注待真机。见 `implementation/19`。
- **第十八段 · 冻结票换源反例（T10/C31-R06）**：新增 `frozen_execution_reverifies_source_even_with_warm_tiles`——冻结票后预热工作图与块缓存（`inserts > 0`），同长度换源执行 `execute_frozen`，断言 `io.identity.source_changed`、无成片、票 `plan_id` 不变。证明暖块/暖工作图命中不绕过票内原片重验。全量门禁 `all gates: ok`。见 `implementation/18`。
- **第十七段 · T01 中间足迹基线**：新增 `core/examples/c31_t01_baseline.rs`，在旧整带路径（`FrameGeometry::source_footprint`）与分块路径（`input_footprint_for`）各自的实际分配点按 footprint×16B 解析计算 `processed` 中间缓冲；证据 `artifacts/c31-verification/t01/baseline.json`。5600×3728/12°：写入 11.06GB→268MB（-97.58%）、单带峰值 120MB→1.5MB（-98.75%），探针断言两项严格小于。仅用尺寸几何、不嵌私有像素。见 `implementation/17`。
- **第十六段 · C32 工作集接口（T09 尾段）**：re-export `TileCacheStats`，补 `block_cache_stats()` 访问器（此前目标块统计无对外出口），新增只读聚合 `ExecutionBudgetView`／`execution_budget()` 把分项账本＋两级缓存＋阶段检查点汇到一处，供 C32 在同一账本上决定准入；不新增状态、不改上限、不调度。定向组 14→15，全量门禁 `all gates: ok`。见 `implementation/16`。
- **第十五段 · 执行重开/同票重试同句柄限读（T07 尾段）**：新增 `service::reopen_verified`——单打开句柄取上界 → 分配前租 Source → 同句柄 `read_from` → 按身份核验，租约随字节移交；`export_inner`／`execute_frozen`／在办重试／终态重试／同步复核五处改接，消除"预占后另开句柄"窗口并首次给重开源字节计账。定向组 11→14（正常重开租约进出平衡、同长度换源拒绝不泄漏、超限读入前拒绝），全量门禁 `all gates: ok`。见 `implementation/15`。
- **第十四段 · 分析换绑消费端反例（T12/C31-R11）**：core 加 `analysis_rebind_changes_block_key_global_part`（两个可辨绑定 → 不同块键、同绑定身份不变、显影键不受影响）；service 加 `analysis_rebind_invalidates_warm_tiles_and_consumes_new_mask`（A 预热→B 换绑未命中、等于 B 整图参考、像素可辨）。全量门禁 `all gates: ok`。证据 `implementation/14`。
- **第十三段 · 帧消费回执（T08）**：`FramePacket::into_parts` + service 待确认表（`hold_frame`/`hold_lease`/`release_frame`，按请求身份、同身份再登记先归还旧租）；比较帧与画布帧在移交字节前登记；新增 `prod_frame_ack` 命令；前端 `frame_ack.js` 在原始 invoke Promise 收包即确认（画布帧/并排共用），覆盖超时后迟到成功、未应答不早退、ack 失败上报。service `frame_accounting` 4/4、JS 5/5，全量门禁 `all gates: ok`。未应答的进程级隔离/恢复留真机验证。证据 `implementation/13`。
- **第十二段 · 工作图解码前持租并移交（T07 切片）**：`cache.rs` 的 `insert` 拆成驱逐→租→登记，新增 `insert_with_lease` 接收外部已租额度、不二次计费；`working_for` 把 work 租约从解码前持有到缓存移交，消除"预检 drop 后裸分配"窗口。缓存 13 项测试全绿，全量门禁 `all gates: ok`。证据 `implementation/12`。
- **第十一段 · 合法缩块与分配前计费（T09 切片）**：`core/tiles.rs` 加合法块阶梯（256→128→64→32）与下界；`budget.rs` 加 `available`/`limit` 供实际退租复核；`block_cache` 的 `insert` 改为分配前先租、租约随块移交，新增 `insert_with_lease` 避免双重计费；`render_tiled` 用 `choose_tile_size()` 在预算紧时驱逐后逐级缩块，连最小合法块都放不下则回退整图（保住 BR03 低额度用例）。C31 定向组 7→10，全量门禁 `all gates: ok`。证据 `implementation/11`。
- **第一段 · core 契约基础已落地**：新增 `lumicraft-core/src/tiles.rs`，提供固定锚点 `TileGrid`、目标→源 `input_footprint_for`（直角精确整数足迹／细转 taps 保守足迹／逐级 halo／未知依赖全域）、完整依赖判等的 `WorkKey`（摘要只作索引）、`prefix_dependencies`／`target_dependencies`／`stroke_footprint`／`tile_signature`；`StepContract::canonical()` 作为完整依赖规范串。单元 8/8＋集成 7/7，全量门禁 `all gates: ok`。
- **第二段 · 有界块缓存与像素等价证据已落地**：新增 `lumicraft-service/src/block_cache.rs`（T05 数据结构）：按 `WorkKey` 完整依赖判等、摘要分桶、LRU 驱逐、租约随最后持有者归还、命中/驱逐/驻留计数；5/5 单测。新增 `lumicraft-core/tests/c31_tile_stitch.rs`（T06/C31-02 红线）：直角 Full、点算子、局部增益、**细转**四种路径的逐块 `Region` 执行拼接与整图执行**逐位相等**（RGBA8 全等），证明块级执行可安全地用于所有构图路径。全量门禁 `all gates: ok`。
- **第三段 · render_tiled 接线骨架已落地**：`EditorService` 加 `block_cache` 字段（上限 `max_work_bytes/8`），新增 `render_tiled`：Full/Region 目标按固定锚点块查缓存/执行/拼接，块键含完整上下游依赖＋构图相位＋局部笔画签名；Fit 回退整图；块前观察取消。服务层 5/5：`tiled_full_matches_whole_and_warm_hits`、`tiled_region_matches_whole_window`、`fit_target_falls_back_to_none`、`cancel_before_tiles_returns_cancelled`。全量门禁 `all gates: ok`。
- **第十段 · 正式 Release GUI（T14）**：当前提交 `.app`（commit `0aff1fac`，sha `da648ae3…`）隔离数据根跑真 GUI 主路径 **10/10**：启动、打开普通图、100% 平移拖拽、手势后存活与画布有效、截图。证据 `artifacts/c31-verification/t14/gui.json`；脚本在工具目录不入库。T14 勾选完成。
- **第八段 · 比较帧封包计费（T08 切片）**：`compare_frame` 的 IpcCopy 租约改为覆盖完整封包（像素+头+元数据上界），不再只租像素。核查画布帧／预览帧／LUT／人物蒙版／分析代理既有计费已覆盖。全量门禁绿。比较帧租约早退（返回裸 Vec）仍需桌面桥消费回执，未改 API。
- **第七段 · 正式 render 接入（T10/T09 切片）**：`render` 对 Full/Region 走 `render_tiled`，Fit 回退；工作图超块缓存上限时回退整图（BR03 低额度用例恢复）；`ExecError::Cancelled` 映到 `ServiceError::Cancelled`。新增配方隔离反例（A 预热→B 不得命中）与取消映射测试。全量门禁 `all gates: ok`。
- **第六段 · 输入租约同句柄接线（T07 切片）**：io 新增 `ReadOnlyInput::read_from(file, bound)`（单句柄限读）；`prepare_source` 改为开句柄取上界→先租→同句柄读，消除元数据预占与另开句柄读取的窗口。2/2 单测、全量门禁绿。T07 剩余（执行重开、两种同票重试、工作图持租移交）未做。
- **第五段 · 块键绑定覆盖修复（C31-01）**：`ImageRecipe::canonical_no_local()` 从配方规范身份剔除局部笔画区，保留分析／人物／复合／LUT 四类绑定；`target_dependencies` 改用它。修复了"拖 LUT 强度或换分析绑定不改变块键"的缺陷。回归 `binding_in_key_tests::lut_strength_changes_block_key_global_part`。全量门禁 `all gates: ok`。
- **第四段 · 局部失效粒度修复（T04/C31-01）**：`ImagingSnapshot::canonical_without_local()` 提供不含局部笔画的配方身份；`region_local_signature` 按块足迹筛出相交笔画／人物／渐变签名；`target_dependencies` 与 `render_tiled` 改用两者组合——改一笔只失效相交块，不再用整个 `plan_id` 击穿所有块。回归 `region_invalidation_tests::only_intersecting_block_signature_changes_on_brush_edit`。全量门禁 `all gates: ok`。
- **尚未接入正式执行路径**：`render_tiled` 目前只有测试消费者，**未接到** `render`／`execute_preview`／冻结出片的正式调用点，故 T02–T06 不勾选完成。接入必须连同 T07–T11 的租约移交、分配前预算、取消映射、冻结票反例（C31-R06）与正式入口一起做——半成品接到冻结出片会让缓存绕过原片重验。按 T01 锁定旧路径基准后再判定复用／缩块的实际收益。

## 1. 锁定对照与做实执行契约

- [x] **T01 · 锁样片、操作与基准。** 登记一张 C14 已准入普通图、一份已获准 `.cube`、一张既有 RAW 和一个代表大图目标。用当前正式路径锁定真正物化大足迹的构图／目标，采 C31-03 的旧版读／写、阶段求值与实际分配基准；为 C31-02 锁定参考、接缝、工作锚点及非零 Region 的独立源足迹上界。记录包／源码身份和命令，私有样片只留本机。
- [x] **T02 · 从两层计划派生工作身份。** 接实 `StepContract` 与缓存键，区分显影、LUT 前缀和准确目标块；保留 `imaging_id`、`plan_id`、冻结票和现有解码／资源／分析入口。用完整规范显影和上下游依赖判等，摘要只作索引（D1）。
- [x] **T03 · 编译目标块与输入足迹。** 在 `plan.rs`／`exec.rs` 把 100% O 网格、完整 Fit 采样格、直角重排、细转 taps、逐级 halo、外部分析映射和全局保守范围接到计划实际消费处。尺寸、块边界与临时量用有界算术（D2）。
- [x] **T04 · 按真实笔画贡献派生局部依赖。** 将 `local.rs` 有序笔画／羽化足迹接到目标块依赖，保留作用顺序及人物对象绑定。增删、擦除、撤销与换映射不会留旧边；只在可证明时排除不相交的笔画（D1）。

## 2. 接通 CPU 执行、持有与正式入口

- [x] **T05 · 做一个有界块复用入口。** 接 S 前缀及准确目标块两个检查点；保留已有显影缓存和分项预算。登记容量、命中、驱逐与实际执行计数，持有只读块的消费者拿到同一租约，不为完整成片驻留目标缓存（D1、D3）。
- [x] **T06 · 在块或带内求值。** 复用现有算术串起代表性逐像素段、邻域暂存及共享源块取样；改掉旋转目标依赖大源足迹中间图的路径，保留各旧分支的逻辑累加顺序、alpha 与量化口径及源跨块修补（D2）。
- [x] **T07 · 补齐输入和显影的租约移交。** 会话核验不再整份复制原片字节；初开、兼容单张、冻结执行和两种同票重试使用同句柄限读和身份入口：只验走固定窗口，冷显影在原票实读核验后共享同内容源字节，否则先租后加载。工作图在解码前取租约并移交实际持有者，检查存在的应用侧样本临时量；不把平台内部内存记成可控量（D3）。
- [x] **T08 · 接执行与交付缓冲的分配前预算。** 给线性结果、块／带、帧／完整 IPC 包、PNG 和 JPEG／Fit2048 适配缓冲接真实持有期。普通和并排共用原始响应消费回执，接通迟到、补发与未应答实例隔离／安全重开，保持帧格式和发布语义；沿用编码质量与 ICC／alpha（D3）。
- [x] **T09 · 实现低额度退路、取消和 C32 接口。** 在正式分配点验证驱逐后实退、合法缩块及无解诊断；在缓存消费、块／带及修补检查点接取消，贯穿格式适配并保留正式批项终态和票规则。暴露单次执行工作集、计费及回收边界，不新增调度状态（D3–D4）。
- [x] **T10 · 接已有正式入口与低噪观测。** 串普通／试用预览、并排、兼容单张和冻结 Original／Fit2048；复用 `TraceLog` 在实际调用、分配和写入点取计数。确认快速路径和命中仍经过原回执、原片重验及冻结门禁（D4）。
- [x] **T11 · 补齐真实资源与分析的单次计费。** 给本机 LUT／确认覆盖的冷读取、解析重叠和驻留移交，以及已有离线分析的应用侧代理／样点复制接分配前预算。保留供应者、内容和映射校验，不新增任务调度或更改档库（D3）。

## 3. 只做必要验收并交付

- [x] **T12 · 合跑依赖和像素定向组。** 用同一合成夹具对照足迹、接缝、缩放和各正式入口，集中做正式成片独立读回。附暖态／驱逐、撤销、分析换绑、重验及回执反例和真 RAW 显影／分析键检查；真实交互留 T14（C31-01、C31-02）。
- [x] **T13 · 合跑资源与失败定向组。** 与 T01 做一次同口径大图对照，复用 T12 参考与正式输出调用，按规范取实际读写、缩块及分配前计费记录；用同一探针覆盖单份原片额度下同票出片、租约移交、冷加载、驱逐仍持有、迟到／未应答封包及冻结批项取消／失败；复用冻结 A／预热 B 的证据。不在 GUI 重演竞态（C31-03、C31-04）。
- [x] **T14 · 只跑一次正式 Release GUI 主路径。** 用隔离应用数据，在同一普通单人图上取得真实确认蒙版、挂已准入 LUT，完成缩放、平移、强度拖动和修边，登记有效帧／阶段计数和构建身份。成片读回由 T12 集中验证；不另制 DMG、不重跑 C13／C14 矩阵（C31-01）。
- [x] **T15 · 跑最终门禁并备齐交付。** 执行 `./scripts/check.sh`，核对专项均实际运行。`implementation/` 一份摘要按 C31-01～04 逐项记录结果与证据定位，并给出 T14 已验 Release `.app` 位置、启动方式、未测边界和 C32 接续入口。原始证据留 `artifacts/c31-verification/`，文档只用匿名夹具标识与构建信息，不带私有样片、素材或路径；不代签 C23／C24。
- [x] **T16 · 核对交付后合并规范并归档。** T01–T15 均完成且必验通过才合并唯一增量。先移除 C30 遗留的内嵌标题和 `## ADDED Requirements`，将 C25、BR01、C30 的分组标题改为不被视作 Requirement 的说明文字；不改正文、原场景号或历史证据状态。对归回唯一 `## Requirements` 的主规范做严格校验，再合 C31 并复核严格校验、归档任务及 V2 状态和 OpenSpec 索引。
