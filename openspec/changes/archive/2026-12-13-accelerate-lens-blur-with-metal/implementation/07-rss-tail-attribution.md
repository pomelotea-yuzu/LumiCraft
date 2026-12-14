# 07 · RSS 尾值归因（2026-12-14，接手第一步）

> 只做归因，不改产品源码、不改判据、不预判一定是 TIFF 或 Metal。按[暂停交接](../HANDOFF.md)第 1 步，用 strip-r1 失败候选**同轮已有证据**区分三类内存（仍持有的大块／已空未退页堆／平台共享页），给窄修提供依据。不重做已经跑通的混合流程。

## 结论先行

1. **尾值是稳定残留，不是"正在回收"**：批终 t=81.20s 后 RSS 从 ~1,588,480 KiB 一次性掉到 1,262,208 KiB，随后 10 秒采样（41 点）平在 1,262,176–1,262,224 KiB，波动 ≤48 KiB。差额来自一次确定性释放，之后没有后续回收在推进。
2. **峰值不在批导成像期**：全局峰 2,007,456 KiB 出现在 t=64.22s（scope-confirmed／batch-admit-intent，即整组提交前的准备阶段），不是 A/B 的散景成像/编码期。判据的峰是准备期峰，尾是批终残留，两者不是同一批对象的一进一出。
3. **尾值构成按 vmmap 分区**（1,233 MiB RSS，ps 口径；与 vmmap resident 非同一口径，不能直接相加）：
   - 平台共享只读页约 879 MiB：__TEXT 662,118 KiB + __LINKEDIT 93,593 KiB + __OBJC_RO 80,384 KiB + __AUTH_CONST 43,417 KiB。这部分 COW/文件映射共享，**交接明确不得当作可回收 RSS**，也不是本次对象。
   - `Malloc Large`（在用）395,776 KiB（~386 MiB）。
   - `Malloc Large (empty)` 247,910 KiB（~242 MiB）：**已 free 但 malloc 未归还 OS 的页**，是本轮最可疑、且与"超标 252 MiB"量级最接近的一项；但交接明令不得把它单独等同可回收量，须先找持有者/归还路径。
   - `Malloc Small` 81,715 KiB、IOSurface 5,824 KiB、其他零散。
4. **超标口径**：峰 2,007,456 KiB、尾 1,262,176 KiB、尾上限 1,003,728 KiB，超 258,448 KiB（252.4 MiB）。峰受"不得抬高"约束，唯一合规方向是降尾。

## 同轮阶段对齐（RSS × timeline，均为 time.monotonic 时基）

| 阶段 t（相对首采样） | RSS 区间 KiB | 说明 |
| --- | --- | --- |
| app-launch 0 | 545,216 → 1,221,728 | 启动爬升 |
| bokeh-lens-ready 12 | 903,312–1,850,032 | 散景估计/应用，出现一次 ~1.85G 尖峰 |
| ordinary-a-ready 42 | 1,428,560–1,991,808 | 准备期高位 |
| **全局峰 64.22** | **2,007,456** | scope-confirmed / batch-admit-intent |
| batch-submitted 67.64 | 1,023,568–1,993,504 | 提交后开始回落 |
| analysis-done 71.20 | 1,228,672–1,605,584 | 批中人物并进 |
| **batch-terminal 81.20** | 1,588,480 → **1,262,208** | 一次性释放 ~326 MiB |
| terminal +0..10s | 1,262,176–1,262,224 | 41 点平台，无后续回收 |

证据：`short-trace/mixed-d3-strip-r1/{rss-samples.jsonl,result.json(timeline),terminal-observed.json,vmmap-tail.txt,rss.json}`。

## 代码侧持有者/归还路径（静态入口，待窄修验证）

- `crates/lumicraft-core/src/work/storage.rs`：`FloatSamples::filled` 对 ≥32 MiB 走 mmap（`Pages`，Drop 即 munmap 立即退页）；但 `WorkingImage::from_samples` 直接把 `Vec<f32>` 包成 `FloatSamples::Heap`。核心 `exec.rs` 的输出图（region/full/film/band、`band_from_lens_frame` 的 `.to_vec()`）大量走 `from_samples`——**这条路径的浮点缓冲不走 mmap，靠 malloc 回收**，是"仍持有/未退页大块"的第一入口。
- `crates/lumicraft-io/src/decode.rs`：strip-r1 已含普通路径改 `WorkingImage::with_limits`（可退页 mmap）与 TIFF 单带读取；**已不是主要嫌疑**，但 `decode_to_rgba16` 仍先出整图 `Vec<u16>` 再写工作图，非 TIFF 大图仍有第二个整图暂存窗口。
- `crates/lumicraft-service/src/lib.rs::reclaim_delivery_residency`（批终、`items.len()>1` 时经 `retry.rs` 调用）：`cache.retain_current(current)` 只驱逐非当前 develop_key 的缓存；再调 `malloc_zone_pressure_relief(NULL, 0)`。`goal=0` 只"建议回收未用页"、力度最弱——与 242 MiB `Malloc Large (empty)` 长期驻留一致，是**归还路径**的第二入口。注意该函数在批终才调，准备期峰值期间不回收。
- `crates/lumicraft-service/src/cache.rs::retain_current`：故意保留当前 develop_key 的工作图（warm），批终不释放当前图——是"仍持有 386 MiB 在用大块"的合理来源，属设计取舍，不能贸然清掉。

## 窄修候选（本页不实施，供授权后逐项验证）

1. 把 `from_samples` 的大缓冲也纳入可退页存储（构造后转为 `Pages` 或等价 mmap），使输出图/散景带 Drop 即退页；需保证像素逐位一致，并重跑受影响计分腿。
2. 评估 `malloc_zone_pressure_relief` 的 goal 与调用时机（批项终态当刻、编码完成后），让 empty 大块在尾段前归还；**不动 C32 预算上限、不改采样口径**。
3. 若尾值仍高，再审视准备期峰值是否留下未释放的中间工作图（bokeh 1.85G 尖峰、ordinary-a 1.99G 高位到批终未完全退）。

### 窄修 ① 已实施（2026-12-14，用户授权"1"）

- 落点：`work/storage.rs` 新增 `FloatSamples::from_vec`（≥32 MiB 拷入 `Pages` 后原 `Vec` 立即 drop，逐位一致、mmap 失败显式报错不回退）；`work.rs::from_samples` 改用它。这样输出整图/散景带/film 输出的浮点大缓冲在最后持有者 drop 时 munmap 立即退页，不再依赖 malloc 归还 242 MiB `Malloc Large (empty)` 那类页。
- 定向验证全绿：`cargo check` 三 crate；storage 3/3（含 NaN payload / -0.0 逐位一致）；core lib 280/280；`c19_compositing` 8/8；`c33_cpu_reference` 3/3；core `c33_lens_producer` 5/5；service lib 264/264（含 4 条 T11 lifecycle）；`c33_lens_receipt` 2/2；真机 `c33_metal_conformance` 6/6；`fix03_export_exec` 2/2；clippy `-D warnings` 净、`cargo fmt --check` 通过。
- **尚未验证 RSS 收益**：未构建新包、未真机重跑混合串、未跑全量门禁（遵守"做完再全量"，且判据必须用新包）。**不能据本轮定向绿签 T12 或 C33-01/02/03**。下一步须按交接第 2～3 步：新包禁网混合 RSS 看尾值是否 ≤50%，再 T12 计分与 T13 全量门禁；若尾值仍高再评估窄修 ②。

以上任一项改动后，必须按交接第 2～3 步用新包重跑混合 RSS + T12 计分 + T13 门禁；不用旧包/旧门禁代签。

## 边界

- 不预判 TIFF/Metal；不把 `Malloc Large` 与 `Malloc Large (empty)` 相加当可回收 RSS；不改 C23 锁表、C32 上限、R05 语义。
- 不签 C33-01/02/03，不代签 C23/C24；本页只是归因记录，不是 T12 通过或最终候选。

### 新包混合 RSS 复验：环境边界（2026-12-14）

- 新包 `a0735355…` 已构建并另存 `artifacts/release-evidence/c33-fromvec-r1-a0735355/`（构建日志 `release/build-fromvec-r1.log`）。strip-r1 失败候选未覆盖。
- 本 agent 执行环境无法嵌套 `sandbox-exec`：`C33_NETWORK_DENIED=1` 启动即 `sandbox_apply: Operation not permitted`（offline-probe rc=71），与历史成功轮的 rc=1 + `PermissionError errno 1` 不同。故本次新包复验走**无禁网**（`mixed-fromvec-r1-open`），只用于测 RSS 尾值与窄修①收益；禁网独立一项**不在本轮见证范围**，须用户本机前台补跑，不冒充通过。
- 已确认无嵌套沙箱时 app 可被 AX 识别（app_pids 命中），新包功能路径可跑。

- 实际尝试新包混合 RSS 复验在本 agent 环境两处受阻，**均非产品问题、未产生任何 RSS 结论**：① `C33_NETWORK_DENIED=1` 时 `sandbox_apply: Operation not permitted`（rc=71）；② 去掉禁网后 app 可被 AX 识别（`mixed-fromvec-r1-open` app_ready pid=92875），但 RSS 采样所需 `/bin/ps` 被内层沙箱拒绝（`PermissionError: [Errno 1] Operation not permitted: 'ps'`），脚本在 `attribute_web()` 崩溃。macOS 无 `/proc` 替代、`pgrep` 不返回 RSS，无合规绕过。
- 因此新包 `a0735355…` 的 RSS 尾值**未测得**；`mixed-fromvec-r1*` 两次运行均不构成 T12 证据，不签任何项。须由用户在自己前台终端用同一新包跑禁网混合（命令见下），再由 `c33_verify_d3.py` 独立复核。

用户本机前台复验命令（新包已就位，无需重建）：
```sh
cd /Users/yangzhicheng/Developer/project/LumiCraft/artifacts/c33-verification/short-trace
C33_MIXED_RUN=mixed-fromvec-r1 C33_NETWORK_DENIED=1 C33_RSS_MAP=1 PYTHONDONTWRITEBYTECODE=1 python3 c33_mixed_d3.py | tee mixed-fromvec-r1.log
PYTHONDONTWRITEBYTECODE=1 python3 c33_verify_d3.py mixed-fromvec-r1
```
判据：`d3-verdict.json` 全 true，其中 `rss_tail_at_most_half`（`last*2 <= peak`）为本次窄修①的验收点；`binSha256` 应为 `a0735355…`。禁网见证回退到用户本机后才成立。

### 新包实测：窄修①失败（2026-12-14，用户本机 mixed-fromvec-r1）

- 用户本机禁网混合串跑通，11/12 项过，**唯一失败 rss_tail_at_most_half**。禁网腿本机 rc=1 + PermissionError 生效（新轮 offline-probe 证实）。binSha `a0735355…` 一致。
- RSS 对比：峰 2,009,808（旧 2,007,456，未变）；尾 **1,271,792（旧 1,262,176，+9,616 更差）**；尾/峰 0.633（旧 0.629），未达 ≤0.5。尾段 t=81s 后平在 1,271,744–1,271,792，仍是稳定平台。
- vmmap 对比：`Malloc Large` 在用 **386.5M 完全不变**；`Malloc Large (empty)` 从 242.1M **涨到 427.0M（+185M）**；physical footprint 697.2M→888.0M。
- **归因结论反转**：窄修①的假设（from_samples 大缓冲走 malloc 不退页）被证伪。from_vec 确实把那些缓冲拷入 mmap 并 free 了原 Vec——所以 empty 大块膨胀 185M——但**常驻 386.5M 在用块纹丝不动**，且 malloc 更没归还 empty。这正印证交接警告"empty 数不等于可回收 RSS"：问题不在"谁 free 了"，而在 **malloc 归还路径**：`reclaim_delivery_residency` 的 `malloc_zone_pressure_relief(NULL, 0)` goal=0 力度太弱、且只在批终调用，427M empty 长期驻留。尾值主体是常驻持有 + 未归还 empty + 共享只读页，窄修①三者都没动。
- **决定**：窄修①不达标、不签。窄修①的源码改动（from_vec）是否保留待用户决定：它对像素无害（定向全绿）但无 RSS 收益且增加 mmap 拷贝开销，倾向回退以减小变更面。转向窄修②（调 pressure_relief goal/时机）或先补更细的归还路径取证。不签 C33-01/02/03，不代签 C23/C24。

### 窄修②判断搁置：证据显示病根在服务账本之外（2026-12-14）

原拟调 `reclaim_delivery_residency` 的 `malloc_zone_pressure_relief`，但动手前查证推翻了这个方向，**未改源码**：

1. **goal=0 语义被代码注释误导**。Darwin SDK `malloc.h:521` 官方注释：`goal=0` = "attempt to achieve **maximal pressure relief**"、`zone=NULL` = 检查所有 zone。源码 `lib.rs:3317` 注释写的"goal of 0 advises reclamation of unused pages only（最弱）"是错的。所以"力度太弱"假设不成立，调 goal 无意义。
2. **服务账本侧已归零**：新轮批终 diag 显示 `cache.bytes=0`、`budget.work=0`、`peakWork=993M`，4 个 diag 中缓存工作图在批终全部释放；`evictions=25`、`skipped=16`（超缓存上限的图跳过缓存、不常驻）。归属内的内存没有残留持有者。
3. **尾值主体在服务账本之外**：vmmap `Malloc Large` 两轮都精确是 **386.5M 在用**（不受 from_vec 影响，完全恒定）+ empty（242M→427M）。diag 的 `memoryScope` 明确写着"进程内分项预算计数；**平台解码器与 WebContent 的内存不可归属，需 Release 采样单列**"。即这 386.5M 是不走 Rust 账本的 Objective-C/Swift 侧分配（ImageIO/CoreGraphics 解码后端）。
4. **WebKit 归属干扰**：新轮 `web_attributed` 失败、`webRssKiB=null`（strip-r1 成功轮是 254M），RSS 尾值里混入了无法归属的 WebContent 驻留，两次不可直接相减。

**结论**：调服务的 malloc 归还（窄修②原方案）大概率无效——386.5M 常驻块不是服务分配的，且 goal=0 已是最大回收。继续在服务侧改是第三次押错假设。真正需要的是**平台解码器侧的持有者取证**（Release 采样单列 / malloc stack logging / 分阶段 vmmap 看 386.5M 何时分配、是否随每张图释放），这超出当前 change 的窄修边界，且 `memoryScope` 早已声明该域需单列。

**当前状态**：窄修①已回退（无净源码改动）；不签 C33-01/02/03，不代签 C23/C24。下一步需用户决定：是否在平台解码器侧立独立取证/窄修范围，或接受该边界按既有 R05/R03 处理方式登记为已知限制。不再贸然改服务源码。
