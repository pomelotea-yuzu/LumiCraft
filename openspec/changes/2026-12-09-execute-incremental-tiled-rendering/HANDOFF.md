# C31 · 按依赖重算与分块执行 · 交接（2026-12-09）

状态：**实施中，用户已解除暂停并要求继续**。提案双审通过并已授权；核心机制、正式 render 接入、定向验证与一次 Release GUI 已落地，全量门禁绿。续作又完成合法缩块、工作图持租移交、帧消费回执与分析换绑反例四段（见下）。C31-01～04 的**完整判据尚未全部勾选**，不代签 C23／C32／C24。

## 最新交接摘要（换对话只需读这一段，2026-12-09 18:33）

- **仓库**：分支 `main`，HEAD `a0b26de`，工作树干净，全量门禁 `all gates: ok`，**所有提交本地未 push**。
- **本会话新增 9 个提交**（早→晚）：`8a66bd1`（T07 尾段同句柄限读）→ `35a1ce5`（T09 C32 工作集接口）→ `d68ee1f`（T01 大图细转中间足迹基线）→ `12fa7f4`（T10/C31-R06 冻结票换源反例）→ `8706e35`（T11/T12/T13 覆盖核查）→ `807e75b`（C31-01～04 判据对照与 T10 边界决策）→ `ce657fb`（T16 前置规范层级整理）→ `8505594`（真 RAW 轨迹更正）→ `a0b26de`（T14b 真 GUI 手势记录）。
- **已核实事实**：T01 基线写入 -97.58%、峰值 -98.75%；真 RAW LUT 轨迹 2/2 本机实跑（develop_key 不变、misses_delta=0）；T14b 真 GUI 强度手势 11/11（EV 0→0.9、r0→r18）。AX 授权可用（`AXIsProcessTrusted()=True`，axlib 走 AX/CGEvent）；`osascript` 被 -10004 拒与此无关。
- **已决策不再重评**：T10 出片块缓存复用**不接**——分带流式写出改 `render_tiled` 会物化整图抬高峰值，Fit 面积平均不能拼块（D2 红线）；块复用收益在交互预览。见 `implementation/20`。
- **唯一剩余项 T08 帧进程级隔离/恢复**：卡点是需让 WebView 的 `invoke` Promise 永不 settle 来制造"未应答"，必须 JS 注入或拦截 IPC，AX 工具够不到；正常收包腿还需**当前构建** .app（含 `prod_frame_ack`），现有 `t14/LumiCraft.app` 是旧构建 `0aff1fac`。下一步：构建当前 Release .app + 写可干预 invoke 的验证脚本。
- **归档前置已完成**：主规范 `openspec/specs/macos-image-pipeline/spec.md` 已整理为唯一 `## Requirements`（17 Requirement/37 Scenario，正文未改）。**未合并 C31 增量、未归档**，须等 T08 完成后做终版校验+索引更新。
- **红线**：私有样片/artifacts 不入库；不 push；不代签 C23/C32/C24；不要把思考过程写进对话。

## 续作提交（2026-12-09，本地未 push）

| 提交 | 内容 |
| --- | --- |
| `807e75b` | T15 判据对照与 T10 边界决策：C31-01～04 逐项证据表（见 `implementation/20`）；明确 T10 不出片接块缓存的理由（分带流式会物化整图、Fit 面积平均不能拼块），块复用收益集中在交互预览，出片块复用留独立 Change。 |
| `a0b26de` | T14b GUI 强度手势补测：AX 真 GUI（复用 t14 同构建 .app）11/11——普通图打开、调整面板、EV 强度 0→0.9 试用态、修订 r0→r18、画布有效、进程存活、截图；证据 `artifacts/c31-verification/t14b/gui.json` + `gui-after-apply.png`（本机不入库）。补 t14 未覆盖的“强度拖动”手势。 |
| `8505594` | T12 真 RAW LUT 用量轨迹已本机实跑：`c13_lut_usage_trace --ignored` 2/2 通过，真 NEF 上强度手势 develop_key 不变、misses_delta=0、LUT 驻留、重开恢复；证据 `artifacts/c31-verification/t12/raw_lut_trace.json`（本机不入库）。此前"真 RAW 需真机/私有样片"的判断有误——测试用合成 2×2 cube 与本机已有 NEF，无需 GUI。 |
| `8706e35` | T11/T12/T13 覆盖核查（T15 取证）：逐项定位现有证据（LUT/人物/外部 External 计费、分析键/换绑、RAW 显影键、成片读回、驱逐仍持有、帧回执、冻结取消回收、T01 大图对照），区分已覆盖与需真机。见 `implementation/19`。 |
| `12fa7f4` | T10/C31-R06 冻结票换源反例：新增 `frozen_execution_reverifies_source_even_with_warm_tiles`，证明暖块/暖工作图存在时冻结执行仍从句柄重验、换源被拒、不发布、票身份不变。见 `implementation/18`。 |
| `d68ee1f` | T01 基线：新增 `core/examples/c31_t01_baseline.rs`，在两条正式路径实际分配点用 footprint×16B 解析计算中间缓冲；证据 `artifacts/c31-verification/t01/baseline.json`。5600×3728/12° 写入 11.06GB→268MB（-97.58%）、峰值 120MB→1.5MB（-98.75%）。见 `implementation/17`。 |
| `35a1ce5` | T09 尾段（C32 工作集接口）：re-export `TileCacheStats`，新增 `block_cache_stats()` 与只读聚合 `ExecutionBudgetView`／`execution_budget()`（分项账本＋两级缓存＋阶段检查点），不新增状态或调度。定向组 14→15，门禁绿。见 `implementation/16`。 |
| `8a66bd1` | T07 尾段（同句柄限读接线）：新增 `service::reopen_verified`（单句柄取上界 → 分配前租 Source → 同句柄限读 → 核验），执行重开 `export_inner`／`execute_frozen`、在办／终态同票重试、同步提交前复核五处改接；重开源字节首次计入 Source 账并随字节移交。定向组 11→14，门禁绿。见 `implementation/15`。 |
| `9fb2ff7` | T09 合法缩块与分配前计费：块尺寸阶梯 256→128→64→32，预算紧时驱逐后逐级缩块；块执行前预租、租约随块移交不双重计费。定向组 7→10。 |
| `871ba69` | T07 切片：工作图租约从解码前持有到移交缓存，消除"预检 drop 后裸分配"窗口；`WorkCache::insert_with_lease`。 |
| `ae29d84` | T08 帧消费回执：帧租约按请求身份登记、前端原始 invoke 收包 ack 才归还；新增 `prod_frame_ack`，画布帧/并排共用 `withFrameAck`；不改帧格式。 |
| `3f2e365` | C31-R11 分析换绑反例：core 块键层 + service 块缓存层证明换绑令暖块失效、消费新蒙版、不重新显影。 |

四段每段前后 `./scripts/check.sh` 均 `all gates: ok`。细节见 `implementation/11`–`14`。

## 已完成的提交（10 个，均本地未 push）

| 提交 | 内容 |
| --- | --- |
| `c73a0d9` | core 执行契约 `tiles.rs`：固定锚点 `TileGrid`、目标→源足迹 `input_footprint_for`、`WorkKey` 完整依赖判等、`prefix_dependencies`／`stroke_footprint`／`tile_signature`；`StepContract::canonical()` |
| `543ae9c` | 有界块缓存 `BlockCache`；块拼接像素等价证据：直角/点算子/局部/**细转**逐块与整图逐位相等 |
| `5cc9e0a` | `render_tiled` 骨架：Full/Region 块复用、Fit 回退、块边界取消 |
| `98dd738` | 修 C31-01 失效粒度：块键改用「不含局部笔画的配方身份 + 相交笔画签名」，改一笔只失效相交块 |
| `634f3ad` | 修块键遗漏绑定：`ImageRecipe::canonical_no_local()` 保留 LUT/分析/人物/复合绑定，拖 LUT 强度会失效 |
| `395e256` | T07 切片：io `read_from` 单句柄限读；`prepare_source` 开句柄取上界→先租→同句柄读 |
| `00433eb` | 正式 `render` 接入 `render_tiled`；预算紧回退整图；`ExecError::Cancelled` 映到正式 `Cancelled` |
| `11924ee` | 比较帧 IPC 租约按完整封包（像素+头+元数据上界）计费 |
| `0aff1fa` | 依赖与像素定向组 7/7（含配方隔离反例、驱逐重算） |
| `6ec114d` | 一次 Release GUI 主路径 10/10 |

## 已验证的关键结论

- **像素等价**：细转逐块反投拼接也逐位相等（`max_diff=0`），块级执行在像素上可用于所有构图路径。证据 `crates/lumicraft-core/tests/c31_tile_stitch.rs`。
- **失效粒度**：改一笔只失效相交块；拖 LUT 强度/换分析绑定全局失效；无关配方不误命中。证据 `tiles.rs` 单测 + `c31_tiled_tests::changed_recipe_does_not_hit_stale_tiles`。
- **预算边界**：工作图超过块缓存上限时回退整图，避免缓存临时租约挤掉必要执行额度（BR03 低额度用例恢复通过）。
- **取消映射**：执行侧 `Cancelled` 现走正式取消终态，不再误判 `Failed`。
- **门禁**：`./scripts/check.sh` = `all gates: ok`（每次提交前均跑）。

## 未完成任务与接手点

按 `tasks.md`，T01–T13、T15–T16 未勾选（T14 已勾选）。**续作进度更新**：T09 缩块与分配前计费、T07 工作图持租移交（切片）、T08 帧消费回执（切片）、C31-R11 分析换绑反例已落地，见 `implementation/11`–`14`；下面各条的"未做"以原始交接为准，已落地部分按新摘要核对。

1. **T01 基准**：已落地（见 `implementation/17`：`core/examples/c31_t01_baseline.rs` 与 `artifacts/c31-verification/t01/baseline.json`），锁定分配点几何口径的旧路径对照，写入 -97.58%、峰值 -98.75%。**剩余**：该基线是几何解析而非运行时分配器采样，真实读/写字节与峰值仍需在 T13 用同探针配合正式入口核对。
2. **T07 尾段**：同句柄限读接线已落地（见 `implementation/15`：`reopen_verified` 接执行重开/两种同票重试/同步复核五处，重开源字节计入 Source 账）。**剩余**：工作图租约移交到量化/编码的最后读取尚未做（`render` 的 `_scratch` 目前覆盖执行期，但 `preview_flow` 的量化在租约之外）——属 T08 链。
3. **T08 尾段**：比较帧仍返回裸 `Vec<u8>`，`_lease` 在函数返回时归还——早于桌面桥真正消费封包。画布帧用 `FramePacket` 解决了这点；比较帧要同样处理需改对外返回类型或补原始 invoke 响应消费回执（审阅 R02 的「不改帧格式但补回执」）。**若无法接入可观察的消费回执，按提案边界先停下确认，不要假定 `Response::new` 或函数返回等于释放。**
4. **T09 尾段**：合法缩块（驱逐后默认块放不下但合法小块可用）与无解诊断已落地（见 `implementation/11`）；C32 工作集/计费/回收接口已显式暴露（见 `implementation/16`：`execution_budget()` 聚合视图 + `block_cache_stats()`，纯只读、无新状态）。**剩余**：无——T09 已闭环。
5. **T10 尾段**：冻结票换源反例已补（见 `implementation/18`）。**决策**：不为冻结/出片接块缓存复用——分带流式写出改 `render_tiled` 会物化整图、抬高峰值，Fit 面积平均不能拼块（D2 红线）；块复用收益集中在交互预览，出片是一次性执行。C31-01～04 的像素/身份/预算判据均已有证据，详见 `implementation/20` 的逐项对照。若后续确需出片块复用，另立 Change 设计 Fit 块采样语义并附像素等价证据。
6. **T11**：LUT、人物蒙版、分析代理的冷读计费经核查既有实现已覆盖（External 分项），未新增测试。
7. **T12 尾段**：真 RAW 显影/分析键检查、分析换绑消费端反例、同目标正式成片独立读回未做。
8. **T13**：资源与失败定向组整体未做——单份原片额度同票出片、租约移交、冷加载、驱逐仍持有、迟到/未应答封包、冻结批项取消/失败。
9. **T15/T16**：T15 判据对照已落地（`implementation/20`）。**T16 前置层级整理已做**（主规范 `openspec/specs/macos-image-pipeline/spec.md`：C25/BR01/C30 分组标题改为非 Requirement 说明文字，移除 C30 遗留 `## ADDED Requirements` 与重复的 `# macos-image-pipeline · C30 增量规范` 一级标题；校验后唯一 `## Requirements`、17 Requirement/37 Scenario 全保留、正文语义不变）。**仍未做**：合并 C31 增量、严格校验、归档并更新 V2 状态与 OpenSpec 索引——须等真机项（T08 进程级隔离、真 RAW 轨迹、GUI 手势）完成，不提前归档。

## T14 的实际边界

`artifacts/c31-verification/t14/gui.json` = 10/10，覆盖：当前构建身份一致、隔离数据根启动、自动打开普通单人图、进程存活、主窗口有效、100% 平移拖拽手势、手势后存活与画布有效、截图。
**未覆盖**：GUI 中确认蒙版、挂 LUT、修边的真实手势（tasks.md 中 T14 原文要求这些）。**已补**：强度拖动（EV 0→0.9、试用态、修订推进）见 `artifacts/c31-verification/t14b/gui.json` 11/11。像素对照由自动化 T12 覆盖。交接时不要把 T14 表述为「完整走了确认+修边主路径」。

构建身份：commit `0aff1fac`，二进制 sha256 `da648ae3081b7d01…`，`.app` 在 `artifacts/c31-verification/t14/LumiCraft.app`。DMG 环节被沙箱 `hdiutil` 拦截（与 C14 同），`.app` 已生成。

## 关键设计决策与踩坑

- 直角（含四分之一转）必须用 `exact_source_footprint`，**不能**用 `FrameGeometry::source_footprint`（后者带 ±1 taps 余量，会让 100% 块足迹越界）。细转才走保守 taps 足迹。
- 块键的全局部分必须来自 `ImageRecipe::canonical_no_local()`——它保留全部绑定但剔除局部笔画。只清快照的局部区会丢 LUT/分析绑定；直接用整个 `plan_id` 会让改一笔击穿所有块。两者都踩过并修正。
- 预算紧时不缓存：工作图字节数超过块缓存驻留上限时 `render_tiled` 回退整图，否则缓存临时租约会挤掉必要执行额度。
- 执行侧 `Cancelled` 必须在错误映射层就转成 `ServiceError::Cancelled`，不能留给调用点逐个判断。

## 接续建议

从 T01 基准开始：先锁定旧路径读/写/分配基准（C31-03 放行前提），再按 T07 尾段 → T08 尾段（含桥接回执，需确认能否接入）→ T09/T10 → T12/T13 → T15/T16 顺序推进。T08 的桥接回执若无法接入可观察边界，按提案停下请用户决定，不要假定传输已释放。

证据索引：`implementation/01`–`10` 各段摘要；`artifacts/c31-verification/` 原始证据；脚本 `~/Developer/tools/uiauto/`（不入库）。
