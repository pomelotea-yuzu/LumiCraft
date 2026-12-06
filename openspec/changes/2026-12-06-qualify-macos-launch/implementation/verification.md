# C12 · 判据证据

状态口径：`pass` 有可复核证据；`untested` 未测或证据不足；`blocked` 明确阻塞。本文是 C12 唯一的验证记录，历史编号只作引用。
记录时间：2026-12-06。代码基线：`53acb85`（本地提交，未 push）。全量门禁 `./scripts/check.sh`：`hygiene / fmt / clippy / cargo test / 93 项 Node 用例 / all gates: ok`。未带链接的 `apps/…`、`crates/…`、`tools/…`、`artifacts/…` 均为仓库根相对路径；`~/…` 为本机路径。

## 输入、环境与证据索引（T01）

| 项 | 结论 | 证据 |
|---|---|---|
| 许可 RAW 录制模式 | **pass（文件级核实）**：`_DSC3505.NEF`、`_DSC6640.NEF`、`~/Pictures/精选/_DSC2916.NEF` 的 Nikon MakerNote `0x0093=3`，按维护者核对表为 `Lossless compressed`；SHA-256 与 C03 登记一致。不据此推断位深或系统资源驻留。 | `python3 tools/nef_compression.py <nef...>`；映射来源 [ExifTool issue #117](https://github.com/exiftool/exiftool/issues/117)（kmilos 对 Z 6 II / D6 菜单的逐项核对、LibRaw 作者参与）；[C03 样片盘点](../../archive/2026-12-02-establish-macos-image-pipeline/implementation/02-baseline-and-samples.md#2-raw-样片盘点r-集)。 |
| 目标机与系统 | 本机 `Mac17,9` / Apple M5 Pro / arm64 / 24 GB / macOS 27.2.1 (26B131)，与 C02/C03 基线同机。 | `sw_vers`、`uname -m`、`sysctl -n hw.model hw.memsize`。 |
| 干净离线目标系统 | **blocked**：当前环境有开发工具链、仓库与应用历史状态，无法构造「无工具链／无仓库／无历史状态／未预取目标 RAW」的独立系统。 | 环境限制，不以本机开发会话冒名。 |
| C04 B11 无导出 EV 基线 | **pass（证据可取；是否口径匹配仍按原协议判）**：`fa1e05c` + 只观测探针的补丁 SHA-256 `8937864d…`、20 轮原始日志、分析与驱动脚本均在；同机、同视口 1600×1000 物理像素 / DPR 2、同两类源摘要。 | `artifacts/c05-verification/c04-probe.patch`；`artifacts/c05-verification/c04-baseline/perf/{production.jsonl,t02-perf-script.json,t02-perf-analysis.json}`；`~/Developer/tools/uiauto/c05_t02_{perf,analyze}.py`；[C04 基线 §4](../../archive/2026-12-03-deliver-basic-adjustments/implementation/02-c04-baseline.md#4-无导出-ev-基线b11-同口径)。 |
| 真实旧档／预设 | 编辑旧档可取（user_version 1）；带预设的 v2 库在本机系统数据域，带 `-wal/-shm`，需在应用完全退出后做 SQLite 一致备份，不拷活库主文件。 | `artifacts/c05-verification/c04-baseline/lumicraft.edits.sqlite3`；`~/Library/Application Support/app.lumicraft.prototype/workspace/`。 |
| L02 独立初次使用者 | **blocked**：本轮没有可安排的独立新手；不请老大代验，不以交付方自测替代。 | 执行边界见 C12-05。 |

## 安装包身份与候选包冒烟（真终端构建）

老大在真终端跑完 `npm run build:candidate` 后产出 `target/aarch64-apple-darwin/release/bundle/dmg/LumiCraft_0.1.0_aarch64.dmg`（5.4 MiB，SHA-256 `dfd6ebcac733b18d4a61e0ef8a380d3af8b3b021c2e6783b8e931eeae613dcbc`），构建提交 `e6dfd531…`。身份记录 `artifacts/c12-verification/build-identity.json`：arm64 / aarch64-apple-darwin / macOS 27.2.1 (26B131)，`Signature=adhoc`、`TeamIdentifier=not set`、`notarized=false`、`published=false`，**仅内部发布候选**。从 DMG 复制出的 `LumiCraft.app` 再跑同一 AX 冒烟，**8/8 PASS**，证据 `artifacts/c12-verification/c12-candidate-smoke-result.json`；候选包内二进制的 Rust/前端启动链路与源码提交一致，默认页、系统数据域、观测开关与占锁反馈均在安装包内复现。构建脚本原先只找 crate 内 `target`，漏掉 Workspace 根 `target`，已修正并据实际 DMG 补齐身份记录。仍**未**在干净离线系统安装，也未证明断网条件。

## C11 路径真 GUI 冒烟

按 C11 的 AX/CGEvent 路径补跑 Release 二进制真界面（不是安装包）：`~/Developer/tools/uiauto/c12_smoke.py`，输出 `artifacts/c12-verification/c12-smoke.json`。**8/8 PASS**：默认页空白态与隐藏开发入口；会话日志 `dataDirKind=app_data_dir`、`devEntry=false`、`photos=[]`；默认无 `c12-preview.jsonl`；仓库 `artifacts/tauri-editing-pipeline` 日志 mtime 不变；显式开发入口开组后产生同钟帧（示例 `clock=rust_instant_since_state_init_us`、`seq=1`、`renderUs=224`、`compositionId=e17d…`）；第二进程占同一数据域时状态区显示 `存档不可用（service.archive.busy）：本次编辑不会写入`。本机因沙箱清掉了 gitignore 的 `src/vendor`，冒烟前用最小 IPC/事件适配（仅 `invoke` 与 `listen`，未入库）恢复前端运行；真终端构建会由 `npm ci` + vendor 脚本覆盖成正式 API，适配不属于候选产物。

## 判据逐项

| 判据 | 结果 | 命令／证据路径 | 
|---|---|---|
| C12-01 干净安装包、默认正式页、系统数据域、支持组合 | **blocked（干净离线系统与真 RAW 闭环）／pass（候选包身份、启动、路径与真 GUI 局部）** | `apps/desktop/src-tauri/src/lib.rs` 默认不加载夹具／不调用 `rawdev`，仅在 `LUMICRAFT_DEV=1` 走原型；`setup` 从 `app_data_dir()` 取日志／导出目录，失败即启动失败，无仓库回退。存档接库错误在开图回执／`prod_edit_status`／`prod_diagnostics` 可见：`apps/desktop/src-tauri/src/production.rs`、`apps/desktop/src/production.js`；自动化 `cargo test -p lumicraft-desktop-proto archive_attach_failure_is_visible_not_silent`；AX 真 GUI 8/8 见上节。**已做**：真终端构建的 `.dmg` 与身份见上节，候选包内应用再跑 AX 冒烟 8/8。**未做**：干净离线系统安装、断网首启、RAW 真显影→保存→重开→全尺寸导出的同机闭环、预期库路径上的旧值读回。因此**不列任何支持组合为已验证**。 |
| C12-02 风景／人像／混合组、真选 20 张、定点 RAW 读回与手势补验 | **untested** | 复用 C11 自动化与 AX 证据：[C11 验证](../../archive/2026-12-05-deliver-export-workflow/implementation/verification.md) 的范围/冻结/尺寸/不覆盖断言仍有效；原生目录选址与 20 张真实出片在 C11 已记 `blocked`，本轮未获新证据。Q-003 四类真手势、L06 放大后接缝观感、非当前 RAW 的冻结票独立读回都需同一候选实机，未以单元断言代签。 |
| C12-03 冷开、Fit/100%、批导重叠与 B11/资源基线 | **blocked（候选实测）／pass（可比基线可取）** | B11 无导出 EV 原始证据与探针见上表；按原协议，候选侧点调色／全质感无导出与真 PNG 重叠、冷开 5×3、暖态分组、20 张批次接纳至终态、圆盘两帧有效负载与 RSS 尾段均未采集。观测接缝：`LUMICRAFT_C12_TRACE=1` 时写 `c12-preview.jsonl`（Rust 同钟 request/response、render、encode、source/seq/代次/构图 ID）与 `c12-export.jsonl`（批次受理到终态、发布/失败/未运行计数）；`prod_boot_hint` 与 `prod_diagnostics` 暴露开关状态。默认关闭，不改成像/写档/调度；AX 真 GUI 已确认默认无日志、显式开启后产生一帧有效同钟记录，但**尚无量测轮次**。RSS 采样器 `apps/desktop/scripts/sample-rss.py` 按 1 s 记录进程树与不可归属 WebContent 数量；本沙箱禁止 `ps`（`operation not permitted`），未取得样本。**没有 p50/p95 数字，不宣称过线。** |
| C12-04 坏源、同名、空间不足、中断与重试 | **pass（写盘分类与存档占锁可见）／blocked（真实 ENOSPC 与中断实机）** | `PngRowWriter` 现在把底层 sink 的真实写盘错误按 `io.publish.*` 分类，`zlib` 自身失败仍是 `io.encode.*`；测试 `cargo test -p lumicraft-io enospc` 的两个用例直接以 `ENOSPC (errno 28)` 打到写行／收尾。`cargo test -p lumicraft-service real_writer_enospc_classification_is_retryable` 钉住该分类可原票重试。保存事务/发布竞态继续引用 `crates/lumicraft-service/tests/archive_crash.rs` 与 `crates/lumicraft-io/src/publish.rs` 既有测试。AX 真 GUI 第二进程占锁时读到 `存档不可用（service.archive.busy）：本次编辑不会写入`（`artifacts/c12-verification/c12-smoke.json`）。**未做**：隔离限额卷上的 Full PNG 实写满、换目录后原票单项重试与读回、按已写未提交／已暂存未发布边界触发的中断。 |
| C12-05 B12 四对与 L02 首次使用 | **untested／L02 blocked** | 同生产构建的圆盘与方向标识、等高留白诊断入口沿用 C05 [B12 设计](../../archive/2026-12-03-deliver-basic-adjustments/design.md#b12--首盘-ab)；四对 AB/BA 的终值、手势、中位数未采集。无独立初次使用者，L02 不代签。 |

## 收口状态

必验项未全部通过：**不冻结支持边界、不归档、不发布、不打 tag、不 push**。候选包已构建并完成局部 GUI 冒烟，待补的是环境/实机证据，不是放宽判据：①干净离线系统安装候选并完成合格 RAW 的 C12-01 闭环；②同一候选完成 C12-02/03/04/05 的真实任务与量测；③安排 L02 独立初次使用者或将 L02 单列 `blocked`。代码侧增量不因环境阻塞回退。
