# C31 · 按依赖重算与分块执行 · 交接（2026-12-09）

状态：**已实施完成，C31 增量规范已合并并归档**。T01–T16 全部勾选，C31-01～04 判据逐项有证据；全量门禁绿。不代签 C23／C32／C24。

## 最新交接摘要（换对话只需读这一段，2026-12-09）

- **仓库**：分支 `main`，工作树干净，全量门禁 `all gates: ok`，**所有提交本地未 push**。
- **本轮收尾提交**：`bc48daf`（未应答帧隔离闸门）→ `fb4aaf9`（隔离/租约计数落盘）。先前 9 段提交见下表与 `tasks.md`。
- **T14 手势**：t14 10/10（启动/打开/平移）、t14b 11/11（EV 强度 0→0.9、r0→r18）、t14c 19/19（检测→确认蒙版→画笔修边 r0→r2→LUT 导入/应用→重开恢复）。三者合起来覆盖 T14 原文；证据 `artifacts/c31-verification/t14*/gui.json`。
- **T08 进程级三腿**：`artifacts/c31-verification/t08/gui.json` **23/23**——干净构建交付帧；注入断点让后端登记租约但前端永不收包，15s 后 `frame_quarantine` 回执 `outstanding=1`、新帧被 `service.frame.quarantined` 拒、不再产出新帧；旧进程退出后同数据根新实例交付合法帧（`quarantined=false`）。注入只改 gitignored JS，构建后已还原。
- **已决策不再重评**：T10 出片块缓存复用**不接**——分带会物化整图抬高峰值、Fit 面积平均不能拼块（D2 红线）；块复用收益在交互预览。见 `implementation/20`。
- **规范**：`openspec/specs/macos-image-pipeline/spec.md` 已并入 C31 四个 Requirement/Scenario，唯一 `## Requirements`（21/41），`--strict` 通过。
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

## 完成状态与接手点

T01–T16 全部勾选。判据与证据索引：

- C31-01～04 逐项对照见 `implementation/20`；失效粒度、绑定覆盖、分析换绑与冻结票换源反例见 `implementation/04`–`05`、`14`、`18`。
- T01 基线、T07 同句柄限读、T08 帧回执与进程三腿、T09 缩块／C32 接口、T10 正式入口、T11–T13 覆盖核查见 `implementation/11`–`13`、`15`–`19`、`21`–`23`。
- T14 手势由 t14/t14b/t14c 三份真 GUI 记录合起来覆盖；T14 单份记录不写成完整签收。
- T16 规范合并与严格校验见 `implementation/24`。

剩余边界（如实保留，不因归档改判）：T01 基线是几何解析口径而非运行时分配器采样；出片不接块缓存复用；比较帧无独立外层超时，共用同一 ack 与实例隔离命令；C32 调度、C23 真实负载与 C24 同包放行另行授权。

## T14 的实际边界

t14 `gui.json` = 10/10：启动、打开普通单人图、100% 平移拖拽、进程存活、画布有效、截图。t14b 补强度拖动 11/11。t14c 补检测→确认蒙版→画笔修边→LUT 导入/应用→重开恢复 19/19（`artifacts/c31-verification/t14c/gui.json`）。三份记录合起来覆盖 T14 原文手势；像素对照与成片读回由自动化 T12 覆盖。
构建身份：t14 为 commit `0aff1fac` / sha `da648ae3…`；t14c 为 commit `fb4aaf9`（当前构建）。DMG 环节被沙箱 `hdiutil` 拦截（与 C14 同），`.app` 已生成。

## 关键设计决策与踩坑

- 直角（含四分之一转）必须用 `exact_source_footprint`，**不能**用 `FrameGeometry::source_footprint`（后者带 ±1 taps 余量，会让 100% 块足迹越界）。细转才走保守 taps 足迹。
- 块键的全局部分必须来自 `ImageRecipe::canonical_no_local()`——它保留全部绑定但剔除局部笔画。只清快照的局部区会丢 LUT/分析绑定；直接用整个 `plan_id` 会让改一笔击穿所有块。两者都踩过并修正。
- 预算紧时不缓存：工作图字节数超过块缓存驻留上限时 `render_tiled` 回退整图，否则缓存临时租约会挤掉必要执行额度。
- 执行侧 `Cancelled` 必须在错误映射层就转成 `ServiceError::Cancelled`，不能留给调用点逐个判断。

## 接续建议

从 T01 基准开始：先锁定旧路径读/写/分配基准（C31-03 放行前提），再按 T07 尾段 → T08 尾段（含桥接回执，需确认能否接入）→ T09/T10 → T12/T13 → T15/T16 顺序推进。T08 的桥接回执若无法接入可观察边界，按提案停下请用户决定，不要假定传输已释放。

证据索引：`implementation/01`–`10` 各段摘要；`artifacts/c31-verification/` 原始证据；脚本 `~/Developer/tools/uiauto/`（不入库）。
