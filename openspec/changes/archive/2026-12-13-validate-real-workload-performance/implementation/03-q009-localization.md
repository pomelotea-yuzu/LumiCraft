# 03 · Q-009 预算拒绝的静态定位与待实机确认项（T03/T05）

日期：2026-12-13。基线 `9b48e3a`。**这是代码路径与量级的静态核对，不是本轮申请点证据**。按 D4/T05/R05：不从错误码或耗时猜根因，须在 T03 用无后台 RAW 100% 轮沿确认票记录首次被拒的申请点、类别/申请字节/在用/上限、仍持有者、显影键命中与驱逐。

## 已知线索（历史 trace，非本轮）

FIX06 `artifacts/fix06-verification/gui-raw/…/fix02-trace.jsonl` 记录 `_DSC3073.NEF`（源标识 `sha256:34d33177dc6e#raw`）100% EV 拖动的多条 `phase=error reason=service.budget.work`，分布在不同 `generation/intent/seq`（如 gen4/intent2/seq5、gen29/intent5/seq27、gen51/intent8/seq48）。`fixed-gui-raw` 修后重试终帧仍被拒。FIX06 已明确：**trace 是入队口径，实际申请点未定位，未提高额度或降精度，带量测交 C23**。

## 静态核对：份额与候选申请点

- RAW 单张显影工作图 = `5568×3712×4×4 = 330,694,656 B ≈ 330.7 MB`（`estimate_bytes`：`SAMPLES_PER_PIXEL=4`、`size_of::<f32>()=4`）。Work 默认上限 `max_work_bytes = 1_100_000_000 B = 1100 MB`（`budget.rs::BudgetConfig::default`）。**一张 RAW 工作图约占额度 30.1%，额度只放得下 3 张**。
- `develop_key` 随 EV 变化（`exposure.ev` 进显影输入），每次 EV 步进即 miss 并新建工作图（`lib.rs::working_for_with`：`cache miss → reserve(peak) → acquire_work(Work, needed)`）。拖动 48 槽跨多个 EV 值会连续申请 330 MB 级工作图；缓存条目持有租约直到 `reserve` 驱逐（`cache.rs::reserve/insert_with_lease`）。
- 拒绝稳定码只有两类（`budget.rs::try_acquire`）：单项超上限 `over_limit`（`BudgetOverLimit`）与暂时挤占 `squeeze`（`Budget`）。FIX06 的 `service.budget.work` 是后者的对外表现；**静态无法判定**当时是在工作图申请、执行中间缓冲、帧还是 IPC 封包，也无法判定持有者是否本可驱逐。
- 交互准入 `preview_flow.rs::execute_preview` 的 `admit_task(Interactive, …, demand=∅)` **不预留字节**（C32 口径），分配前计费与最后持有者退租由 `working_for_with` 既有路径承担。因此「准入了却显影申请失败」在路径上是可能的，但不能据此认定根因。

## 待 T03 实机确认（硬前置，缺则记缺证）

1. 用无后台 RAW 100% 轮（同 `_DSC3073.NEF`、同视区、同轨迹）沿确认票记录**第一次**被拒申请：申请函数/分项、请求字节、在用、上限、`over_limit` 还是 `squeeze`。
2. 同时刻的工作图缓存命中/驱逐：显影键 hit/miss、已持有工作图数量与字节、哪个租约仍持有、是否可驱逐。
3. 区分四类占用：显影工作图（`Work≈330 MB`）、执行中间缓冲、预览帧（`PreviewFrame`）、IPC 交付封包；不从阶段耗时反推。
4. 用同轨迹、同目标真 RAW 参照核对末值像素、租约归还与拒绝语义，确认准确终帧不被延后、不新增显影路径。

## 已实施：只观测的 Work 拒绝申请点接缝（可复算，不改成像语义）

在 `crates/lumicraft-service/src/lib.rs` 增加一条 bounded、受控的 trace 接缝：

- `work_reject_detail(site, bytes, used, limit, code)` → 稳定文本 `site=… req=… used=… limit=… code=…`，只含受控字节与稳定码，无路径／文件名／像素。
- `EditorService::emit_work_reject(site, bytes, error)` 在**申请失败后**读一次 `budget.snapshot()`，写 `stage="work.reject"` 事件；成功路径零开销。
- 显影工作图申请点标注 `site=develop.work_image`（`working_for_with` 的主工作图租约），解码样本标注 `site=develop.samples`。

验证（`cargo test -p lumicraft-service --lib c23_`，2/2；`cargo clippy -p lumicraft-service --all-targets -D warnings` 干净）：

- `c23_work_reject_detail_is_controlled`：详情无路径分隔符、字段齐全。
- `c23_develop_work_image_reject_records_site`：2×2 普通图、`max_work_bytes=80`，样本租 32 B、工作图需 64 B 被 squeeze；断言稳定码 `service.budget.work`，trace 中 `site=develop.work_image req=64 limit=80`，与 D4「申请点／申请字节／在用／上限／稳定码」逐项对应，可从原始事件复算。

这条接缝让 T03 的实机 RAW 100% 轮能把 FIX06 的 `service.budget.work` 精确落到申请点，不再靠错误码或耗时猜根因。**这不是修复**：未调额度、未跳过显影、未改精度。

### 探针扩展到执行段与实机定位结果（2026-12-13）

初版只标显影段（`develop.work_image` / `develop.samples`）。真机首轮（Fit/100% 48 槽 EV）复现 6 次拒绝但 `c23RejectSites` 为空——拒绝**不在显影段**。按 D4「区分工作图、执行中间缓冲、帧和 IPC」把探针补到执行段 Work 申请点：`execute.fit`（`render_warp_fit`）、`execute.tiles`（`choose_warp_tiles`）、`execute.warp_tile`（`render_tiled` warp 预留）、`execute.block`（`render_tiled` 非 warp 块租约）。全部只在失败路径 emit，成功零开销。

**实机定位（本机 M5 Pro 开发机参考，非门槛）**：

- 构建：git `9b48e3a`，bin SHA-256 `dc515b4b71a3e523ebf055abb91bf2195fa8d690704f8ef6eff55c1d491f66af`，门控 `LUMICRAFT_C12_TRACE=1,LUMICRAFT_C23_TRACE=1`。
- 轨迹：真 `_DSC3073.NEF`（`sha256:34d33177dc6e#raw`），冷开隔离 HOME，点「100%」进 full100，**48 槽非夹限 EV 三角波拖动**（−0.6…+0.6，4 s）。
- 证据：`artifacts/c23-verification/short-trace/q009/`（`result.json` 8/8、`logs/c12-preview.jsonl` 14 条 full100 帧、`logs/fix02-trace.jsonl` 6 条 `phase=error reason=service.budget.work`、`logs/production.jsonl` diag 行）。
- **申请点结论**：6 次拒绝全部 `site=execute.block`，`req=1048576`（1 MiB 块输出），`used=1099038720`，`limit=1100000000`，`code=service.budget.work`；`peakWork=1099038720`（99.9% 上限）。即 100% 拖动下，缓存显影工作图几乎占满 Work 额度，执行段的 **1 MiB 块输出租约**在分配前被 squeeze 拒绝；不是显影工作图本身，也不是帧／IPC 封包。
- 这解释了 FIX06「无后台仍拒」：非批导并发，而是显影工作图缓存驻留 + 执行块租房间的额度竞争。

**未完成 / 边界**：这是开发机参考证据，不锁门槛、不关闭 Q-009 的用户体验目标。T05 按这个申请点评估最小修复，**不改额度、不降精度、不跳过显影**；修复后用同轨迹核准确末值与退租。

### T05 一次定向修复尝试：已证伪并回退（未留改动）

按 `execute.block` 申请点试了「可驱逐缓存让位 + 一次重试」：`WorkCache::yield_for(needed)` 按 LRU 逐出**未被在途持有**（`strong_count == 1`）的显影缓存条目退租，再重试一次；执行三站点（`execute.fit/tiles/block`）走此路径。带单测证明空闲条目退租、在途 Arc/像素/租约不变。

实机同轨迹复核（`q009-verify/`，构建 `8828c574…`）**证伪**：预算拒绝由 6 次升到 40 次，且申请点从 `execute.block` 移到 `develop.work_image`（req=330694656, used=798752768）；无 `work.yield`——逐出时缓存条目都被在途渲染持有（`strong_count>1`），无空闲可逐，重试反而多记一次拒绝。根因不是「空闲缓存驻留挤占」，而是**在途显影工作图 + 缓存驻留共同占满 Work，第三张 330 MB 显影工作图无法装入**。

按 D4「只改实测命中且可证伪的路径」「残留不达标不勾完成」，已**完整回退**这次尝试（`cache.rs` 恢复原状、`lib.rs` 三站点恢复直连 `try_acquire` + `emit_work_reject`，无 `yield_for`/`acquire_exec_work`/`work.yield` 残留）；诊断探针保留。

**结论（第一次尝试后）**：Q-009 已定位，第一次尝试未修复（已回退）。

### T05 第二次尝试：限制显影缓存驻留上限（已修复，真机 2 轮复核通过）

复核第一次证伪的原因时发现关键证据：原始 Q-009 轮（未改代码）诊断 `cache.bytes=992083968`（约 946 MB = 3 张 330 MB 工作图驻留，19 inserts / 仅 2 hits / 16 evictions），而前端 `previewInFlight` 保证**同时只有 1 张预览在途**。即 3 张驻留里仅 1 张可能在途，**另 2 张是纯驻留、无在途持有者，本可驱逐归还**。第一次证伪的 `yield_for` 是"申请失败后再逐+重试"，重试制造了新的在途时序、把申请点推到 develop 段而失败；不是"无空闲可逐"。

- **改动**（`lib.rs`）：显影工作图缓存驻留上限从 Work 全额 1100 MB 收至 `max_work/3`（≈366 MB，容纳一张 RAW 330 MB），给"在途工作图 + 执行块"留余量；小额度（<512 MB，诊断/单测）保持全额以免连一张图都放不下。只动驻留上限，**不改 develop_key/显影参数/精度/输出/额度**。`block_cache` 仍取全额 1/8。
- **确定性证据**（`cache.rs` c23_tests）：
  - `c23_q009_inflight_held_work_squeezes_execute_block`：复现原始现象——在途持有占满 Work 时 develop miss 与执行块均被 squeeze（修复前基线）。
  - `c23_bounded_cache_reserve_frees_resident_for_execute`：缓存上限受限时 develop miss 的 `reserve` 驱逐纯驻留条目并归还租约，执行块小租约成功。
  - 全部 254 service lib 测试 + 全门禁绿（Node 217、clippy、fmt、hygiene）。
- **真机复核：通过（2 轮一致）**。用户授权后，在门控 Release（bin SHA `1e9e223f4deffdba09c35279267f6efd4f1c2abdb4642872a382f0d4c5f1372b`）按同轨迹（真 RAW `_DSC3073.NEF` 100% 48 槽 EV 拖动）跑 2 轮：

  | 指标 | 原始 Q-009 轮（`dc515b4b…`） | 修复后轮 1/2 |
  | --- | --- | --- |
  | budgetRejects | 6 | **0 / 0** |
  | peakWork | 1,099,038,720（99.9% 上限） | **469,106,688 / 469,106,688（42.6%）** |
  | cache.bytes | 992,083,968（3 张驻留） | **330,694,656（1 张驻留）** |
  | full100 帧 | — | 19 / 19（约 10.4 MB/帧、非空白） |
  | service error | — | 0 / 0 |

  证据 `artifacts/c23-verification/short-trace/q009-fixcheck/`、`q009-fixcheck-2/result.json`。draw 有多张不同 digest（随 EV 变化、非卡死），确认帧 3 条、无 service error。
- **末值像素的诚实边界**：修复前/后两轮的 draw digest 有 6 个相同、`before-only` 1 个、`after-only` 2 个，帧数 15 vs 20——**不完全一致**。原因是 48 槽拖动为时间驱动（每轮实际采到的 EV 值随调度漂移）且修复后拒绝消失、渲染帧数变多，并非同槽位像素必相同。因此**不据 digest 序列声称"末值零差"**：现有证据只能说明"修复未引入 service error、画面随 EV 正常变化、帧非空白"。D4 要求的"同目标真 RAW 参照逐通道末值零差"需一次**独立读回轮**（同确认 EV 导出 PNG、独立解码对照，需 GUI），未做前保持缺证，不冒充通过。
- **结论**：Q-009 在 RAW 100% 拖动轨迹上的 `service.budget.work` 拒绝**已修复且 2 轮可重复**（拒绝 6→0、峰值 99.9%→42.6%）。此修复只动缓存驻留上限，未调额度/精度/显影；开发机参考，不锁发布门槛。末值像素严格对照仍缺证（见上）。

## 处理原则（不预先改动）

- 只改实测命中的路径；**不**调高默认额度、**不**跳过真显影、**不**放宽准确帧、**不**饿死后台。
- `CIContext` 复用仅在其为实测热点且不改语义时评估（与 Q-009 backlog 的挂账一致）。
- 若现构建重复同口径轮不再复现，以有效轮与账本证据关闭该观察，**不追造历史根因**；残留不达标不勾完成。

## T03 中发现并修复的另一处 GUI 回归（与 Q-009 无关）

- **现象**：在当前 HEAD（含 12-11 的页面模块化重构 `5eb1a99`）按正常路径「局部 → 人物 → 检测人物」，检测返回后画布抛 `Can't find variable: drawPersonCandidates`，随后又被补一条 `overlayPoint`；错误被当作检测失败，界面不显示候选覆盖。人物分析腿因此无法用于混合串，也会影响 C24 出包后的 C14 功能。
- **根因**：重构把覆盖层绘制搬到 `apps/desktop/src/overlay_renderer.js`，但 `drawPersonCandidates`（以及 `nearHandle` 用到的 `overlayPoint`）留在 `production.js` 按模块内函数定义，ES 模块下对渲染器是未定义自由变量。C32 归档候选 `83631f3` 早于该重构，所以历史证据没有暴露它。
- **修复**（只动绘制接线）：`drawPersonCandidates` 整体移入 `overlay_renderer.js`（用 view 快照里的 `person/mapping/composition`，与其余覆盖层一致）；`production.js` 恢复同语义 `overlayPoint` 小助手供 `nearHandle` 命中测试。
- **验证**：重建门控 Release `811cd3b3…`，干净会话「局部 → 人物 → 检测人物」2.4 s 内出现「已找到唯一人物覆盖」，无 `Can't find variable`。
- **边界**：这是产品缺陷修复（回归），不是成像或性能语义变更；`811cd3b3` 之后的门槛证据（EV fix2／RSS／24MP 第 3 轮）均在同一修复构建上采。

## T03 中发现的第二处回归：首次镜头保存不初始化当前方案指针

- **现象**：混合串「整组」批导清单把 24MP 散景项判为 `不可用 · 第 0 版 · archive.variant_missing`，只导出其余 3 项。该照片仅经镜头（估计深度→应用焦点→强度）编辑，未做过方案切换。
- **根因**：`save_exact_variant_in`（`archive/variants.rs`，被镜头确认、蒙版、形变等对象保存共用）在`expected=None` 且无方案 id 时为无档照片插入默认方案行，但**没有初始化** `photo_source.current_variant_id`；通用补丁保存路径有这条懒初始化，所以只经通用编辑的照片不受影响。批导清单按 `photo_source` 解析非当前照片时拿不到当前方案，报 `archive.variant_missing` 并把该项排除。
- **修复**（`variants.rs`）：插入默认方案后按通用路径同一 SQL 初始化空指针（`... WHERE current_variant_id = ''`）。
- **确定性证据**：`crates/lumicraft-service/tests/c21_lens_archive.rs::first_lens_save_initializes_current_variant_pointer`（无档照片经镜头确认保存后，指针必须等于新方案 id）；该测试文件 5/5 通过。
- **真机证据**：fix4 构建重跑混合串，24MP 项进入整组清单并实际出片（见 [04](04-ev-baseline.md) 与混合串证据）。
- **边界**：只补指针初始化，不动方案语义、导出清单或成像；影响面为所有共用该保存函数的对象路径（镜头/蒙版/形变），修复后行为与通用保存一致。
