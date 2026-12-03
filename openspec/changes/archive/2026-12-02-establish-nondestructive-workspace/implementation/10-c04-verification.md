# 10 · C04 验证记录（任务 3.1／3.2）

日期：2026-12-03。执行人：本机单人（非作者另走 `review.md`）。
口径与 C03 一致：**命令跑过 ≠ 判据符合**；`pass` 必须有可复核证据，缺样片或缺环境记
`blocked`，证据不足记 `untested`，不把 `ignored` 计为通过。

环境：macOS 27.2.1（arm64）、Apple M5 Pro、Rust 1.99.1、Pillow 13.0.0（仅夹具生成）。
样片（均为用户本人拍摄／自产，**不入库**）：

| 代号 | 文件 | 关键属性 |
| --- | --- | --- |
| R-A | `datasets/raw-samples/_DSC3505.NEF` | NIKON Z fc，5568×3712，EXIF 方向 1，CIRAW decoder=8 |
| R-B | `datasets/raw-samples/_DSC6640.NEF` | NIKON Z fc，5568×3712，方向 1，decoder=8 |
| R-C | `~/Pictures/精选/_DSC2916.NEF` | NIKON Z fc，**真实方向 6**，effective 3712×5568，decoder=8 |
| O-dir | `artifacts/c03-fixtures/o_dir_6.png` | 非默认 EXIF 方向的普通图（自产夹具） |
| O-base | `artifacts/c03-fixtures/o_canonical.png` | 320×192 无方向标记，用于小图边界对照 |

原始日志：本机 `artifacts/c04-verification/`（不入库）；复跑脚本 `run-3.2.sh` 同目录。

---

## 1. 任务 3.2：门禁与专项测试

```bash
bash artifacts/c04-verification/run-3.2.sh          # 逐步记日志，任何 FAIL 都会中断汇总
```

| 步骤 | 命令 | 实测 | 结论 | 日志 |
| --- | --- | --- | --- | --- |
| C04 编辑与存档 | `cargo test -p lumicraft-service --test edit_session -- --nocapture --test-threads=1` | 11 passed / 0 failed / 0 ignored | **pass** | `c04-service.log` |
| C04 注入证据 | `cargo test -p lumicraft-service --test exit_export_injection` | 4 passed / 0 failed | **pass** | `c04-injection.log` |
| C04 观察配方 | `… --test observation` | 6 passed / 0 failed | **pass** | `c04-observation.log` |
| C04 像素对照 | `… --test composition_pixels` | 5 passed / 0 failed | **pass** | `c04-pixels.log` |
| C04 存档崩溃 | `… --test archive_crash` | 3 passed / 0 failed | **pass** | `c04-archive-crash.log` |
| C04 服务矩阵 | `… --test matrix_e2e`（含新 `v18b`） | 13 passed / 0 failed / 1 ignored（RAW 换轴另跑） | **pass** | `c04-matrix.log` |
| C04 服务矩阵 RAW | `… --test matrix_e2e -- --ignored` | 1 passed（`v16` RAW 换轴，需 R-A） | **pass** | `c04-matrix-raw.log` |
| 桌面壳单测 | `cargo test -p lumicraft-desktop-proto --all-targets` | 9 passed / 0 failed | **pass** | `c04-desktop.log` |
| 前端纯函数 | `node --test apps/desktop/src/region.test.js` | 14 passed / 0 failed | **pass** | `gate.log` |

### C03 受影响用例复跑（读图、无损输出、色彩、方向、调度、安全发布）

| 步骤 | 命令 | 实测 | 结论 | 日志 |
| --- | --- | --- | --- | --- |
| 夹具再生 | `python3 fixtures/tools/gen_c03_fixtures.py` | 方向 11 组 + 色彩 15 色块，重贴标签偏差 ≥8 共 8 个 | **pass** | `c03-fixtures-gen.log` |
| 夹具独立复验 | `python3 fixtures/tools/verify_c03_fixtures.py` | 方向 182 项全过；色彩 15 色块 strict 与系统 Little CMS 全一致（max delta 0） | **pass** | `c03-fixtures-verify.log` |
| 夹具端到端 | `cargo test -p lumicraft-io --test fixtures_e2e -- --ignored` | 2 passed / 0 failed | **pass** | `c03-fixtures-e2e.log` |
| 管线端到端（真 RAW） | `cargo test -p lumicraft-io --test pipeline_e2e -- --ignored --test-threads=1` | 1 passed，104.75s（九锚点逐通道最大差 0） | **pass** | `c03-pipeline-e2e.log` |
| io 定向单测 | `cargo test -p lumicraft-io --lib -- --ignored` | 3 passed / 0 failed（97 filtered） | **pass** | `c03-io-lib-ignored.log` |
| RAW 后端 | `cargo test -p lumicraft-io --test raw_e2e -- --ignored --test-threads=1` | 9 passed / 0 failed，18.22s | **pass** | `c03-raw-e2e.log` |
| Swift 独立对照 | `swiftc -O scripts/probes/raw_reference.swift` + `raw_param_sweep.swift`，对 R-A/R-B/R-C 各跑一遍 | 6 次全 PASS；`_DSC3505: 5568×3712 orient=1 decoder=8 预览差 max=0.533`、`_DSC6640 max=0.663`、`_DSC2916 orient=6 max=1.000`；28 档参数扫面无非有限值 | **pass** | `c03-ref-*.log`、`c03-sweep-*.log` |
| RAW 对照端到端 | `cargo test -p lumicraft-io --test raw_reference_e2e -- --ignored --test-threads=1` | 6 passed / 0 failed | **pass** | `c03-raw-reference-e2e.log` |
| 全量门禁 | `./scripts/check.sh` | hygiene／fmt／clippy `-D warnings`／cargo test --workspace／node 全 ok | **pass** | `gate.log` |

**ignored 的处理**：`lumicraft-io` 的 3 条 `raw_e2e` 之外的 ignored 与 `fixtures_e2e`
的 2 条都在上表里以 `--ignored` **实跑**；`cargo test --workspace` 默认口径里剩余的
ignored（本机样片相关）已逐项用对应专项命令补跑并记录，不作为通过依据。

## 2. 环境漂移登记（工具链）

C03 记录的本机夹具工具链是 **Pillow 13.0.0（自带 Little CMS 2.19）**；本次复跑时
`/usr/bin/python3`（3.9）里已是 **Pillow 11.3.0（Little CMS 2.17）**。

第一次跑 `gen_c03_fixtures.py` 时，它把**入库的**三个 `fixtures/expected/*.json` 就地
改成了 2.17 版（`reference_tool.engine` 字符串与随之变化的夹具 PNG sha256）。
这等于悄悄把基准重钉到另一个版本，**已 `git checkout` 还原，不随本节点提交**。

还原后用"已提交的 2.19 期望表 + 当前 2.17 工具链"复验：

| 步骤 | 命令 | 实测 | 结论 |
| --- | --- | --- | --- |
| 夹具独立复验 | `python3 fixtures/tools/verify_c03_fixtures.py` | 方向 182 项全过；色彩 15 色块一致；重贴分离证据 20–60 码值（要求 ≥8） | **pass** |
| 夹具端到端 | `cargo test -p lumicraft-io --test fixtures_e2e -- --ignored` | 2 passed / 0 failed | **pass** |
| 管线端到端 | `cargo test -p lumicraft-io --test pipeline_e2e -- --ignored --test-threads=1` | 1 passed / 0 failed，104.94s | **pass** |

**结论口径**：漂移不改变任何判据数值（strict 通道差仍为 0 码值），因此上表按 pass 记录；
但**不声称已对齐 C03 的工具版本**——严格对齐需要装回 Pillow 13.0.0，留作后续环境准备事项。

## 3. 画面可见性的取证边界

宿主进程当时**没有「屏幕录制」授权**：`screencapture -x` 直接返回
`could not create image from display`。因此本节的 GUI 证据只有两类：

1. 应用自己写在状态栏的帧信息（`帧=240×140 r3 快照=930adc0338d6`）——证明 Rust 出了帧、
   前端收下并绘制；
2. 原生另存为产出的成片文件（`sips` 读尺寸）。

**"画面上真的看得见这张照片"不在我能自证的范围内**，需要截图授权后补一轮目视核对
（已请用户开启）。这条限制在 W01／W05／W06 的结论里都适用，不写成已验证。

**后续（已解除）**：授权补齐后重跑并改用 `screencapture -x` + PIL 舞台亮度统计做目视等价
证据，`artifacts/c04-verification/gui/W0*.png` 即这批截图。这一轮立刻抓到 §4 里的
第 4 条缺陷（覆盖层黑底把整块舞台糊黑）——也就是说本节"自证不到画面可见"的判断是对的，
此前仅凭状态栏帧信息不能证明用户看得见图。

## 4. 任务 3.1：验收矩阵（真 GUI，W01–W07 全部取证完毕）

W01–W07 在 Release 构建 + 辅助功能／截屏授权的 AX 自动化下逐行取证，证据落在
`artifacts/c04-verification/gui/`（不入库）。为让 W03 的「保存失败 → 离页被拦 → 重试／放弃」
在真 GUI 上可确定性触发，桌面壳新增了环境变量开关 `LUMICRAFT_VERIFY_FAULT=archive-write`
（与既有 `LUMICRAFT_AUTOTEST` 同套路，只在首次接入存档时把写失败触发器装进 SQLite），
本节脚本用它取证。

### 真 GUI 复跑中发现并修掉的产品问题

服务层测试全部为绿的同时，真 GUI 一跑就暴露出七处只有"看得见屏幕／读得到实测数"才能发现的缺陷——
这正是 3.1 必须真跑一遍的理由（`b8922ca`／`f24cda6`／`427f71c`／`c190377`／`7cd8922`，第 7 处随 W07 采样修）：

1. **另存为默认落点**：`defaultPath` 原先只给文件名，面板于是停在"上次会话记住的目录"，
   真人看到的就是把成片写进无关目录。现在 `prod_open` 回 `sourceDir`，面板默认打开
   **原片所在目录**并带着 `lumicraft-rN.png` 建议名。
2. **Esc 丢弃草稿没有实现**：设计 §1 与 W02 都写了「Esc／pointercancel 丢弃草稿」，
   前端只接了 `pointercancel`——键盘用户按 Esc 什么都不会发生。已补 window 级 `keydown`，
   有活跃手势时整笔作废并回显已确认值。
3. **大图与 RAW 整屏空白**：Fit 预览把**源尺寸**当成出帧目标，帧一律超出画布被
   `frame_exceeds_canvas` 拒掉，于是 5568×3712 的 NEF 永远不出图（服务层测的是
   全幅导出，撞不到这条）。改为 `previewTarget()` 按画布与缩放算目标，报错文案
   带上"帧 vs 画布"两个尺寸。
4. **画布被覆盖层糊成黑色**：全局 `canvas { background:#000 }` 同时命中 `#overlay`，
   而它 `inset:0` 压在图像上面 ⇒ 帧其实已经出图，屏幕上仍是一片黑。只有截图能发现。
5. **角标卡在「保存中」**：落库线程写完但前端不再被回调，界面停在"保存中 r6"而库里
   已经是 r6。补 `watchSave()`／`savePending()`，角标跟随写线程自己收敛。
6. **退出对比后控件永久禁用、历史按钮不反映深度**：对比态的禁用状态靠各处零散设置，
   退出时漏恢复；撤销／重做按钮则完全不感知服务侧历史。统一收进
   `syncControlsFrom()` 与 `historyEnabled()`＋`syncHistory()`。
7. **诊断里的缓存驻留永远是 0**：`WorkCache` 把驻留字节记在私有字段 `bytes` 上，
   `stats()` 返回的 `CacheStats.bytes` 从未被赋值——W07 第一次实采就报
   `inserts=1 hits=4 但 bytes=0`。改为单一来源（`stats.bytes`），回归
   `cache::tests::stats_report_resident_bytes_not_always_zero` 要求它与 Work 租约相等，
   驱逐与清空后回到 0。同一轮把 `prod_diagnostics` 的快照落到 `production.jsonl`，
   否则"有观测、无复核出口"这件事本身就会让后续 change 重犯。

### 自动化侧的坑（不是产品缺陷，但记录以免重复踩）

- `CGEventCreateMouseEvent` 出来的事件对象调 `CFRelease` 会命中 CoreFoundation 断言，
  直接把 Python 打成 SIGTRAP（真人看到的第二个弹框）；脚本改为不释放。
- 滑杆用 `AXIncrement` 每一步都会触发一次 `change` ⇒ 每步一个修订。验"连续拖动只产生
  一次撤销"必须用真实鼠标拖动（一路 pointermove，松手一次 change）。
- NSSavePanel 的名称栏用 `AXValue` 写绝对路径不生效（既不落目标也不报错）；⌘⇧G 的
  "前往"栏带着历史内容，选中态下的 `type_text` 不替换。脚本因此只"确认面板给的默认名"。
- **按住不放拖动必须发 `kCGEventLeftMouseDragged`**：发 `MouseMoved` 时 WebKit 只收到
  down+up，整段 `pointermove` 消失 ⇒ 画布裁剪／渐变静默不生效（现象是 seq 每次拖动只 +1）。
  改对事件类型后，同一次拖动产出 16 次预览请求并真的生成修订。这条坑差点被误记成产品缺陷。
- 应用数据目录是 `~/Library/Application Support/app.lumicraft.prototype`（不是 bundle id 猜测的
  那个名字），闭环前把它整目录改名挪走才能从 r0 基线开始。

| ID | 状态 | 证据与关键数值 |
| --- | --- | --- |
| W01 | **pass（AX 自动化真 GUI + 截图）** | 见下方「W01 执行记录」。步骤逐条落 `gui/w01-gui-autotest.jsonl`（**累计多轮，最后 50 行即最终轮 50/50 全过**；更早的失败轮次如 44/50 的控制台日志留在 `gui-automation/w01-run*.log`，只作过程记录，不作结论出处）；汇总 `gui/w01-summary.json`；截图 `gui/W01-*.png`；成片 `gui/{tag}-pass1/pass2/global-only/crop-only.png`。 |
| W02 | **pass（AX 自动化真 GUI，10/10 步）** | 见「W02 执行记录」。`gui/w02-gui-autotest.jsonl`（最后 10 行全过）+ `gui/w02-summary.json`（10 步 ok=10 fail=0）；截图 `gui/W02-during-compare.png`。 |
| W03 | **pass（AX 自动化真 GUI，13/13 步）** | 见「W03 执行记录」。`gui/w03-gui-autotest.jsonl`（最后 13 行全过）+ `gui/w03-export-despite-failure.png`。故障由 `LUMICRAFT_VERIFY_FAULT=archive-write` 注入。 |
| W04 | **pass（AX 自动化真 GUI，9/9 步）** | 见「W04 执行记录」。`gui/w04-gui-autotest.jsonl`（最后 9 行全过）。 |
| W05 | **pass（AX 自动化真 GUI，10/10 步）** | 见「W05 执行记录」。`gui/w05-gui-autotest.jsonl`（最后 10 行全过）、`gui/w05-summary.json`、`gui/w05-*.png`（全幅／裁片／扩大／重开／alpha 夹具）。 |
| W06 | **pass（服务层为主 + 真 GUI 交叉）** | 见「W06 执行记录」。像素级逐通道比对在服务层 `composition_pixels`／`observation` 取证，GUI 侧由 W05 的子矩形检查与 W03／W04 的导出行为交叉印证。 |
| W07 | **pass（真 GUI 采样 + C03 同口径补测 + 租约／驻留实采）** | 见「W07 执行记录」。`gui/w07-stats.json`、`gui/w07-supplement.json`、`gui/w07c-budget-cache.json`、逐事件 `gui/w07-gui-sampling.jsonl`、`gui/w07c-gui-autotest.jsonl`（最后 10 行全过）、控制台 `gui-automation/w07b-final.log`／`w07c-final.log`、逐 200ms 内存曲线 `gui/mem-c04-prod.jsonl`。 |

### W01 执行记录（Release 真 GUI，50/50 步通过）

环境：`cargo build --release -p lumicraft-desktop-proto`（HEAD `c190377`）、macOS 27.2.1、
Apple M5 Pro；辅助功能与屏幕录制均已授权。样片：`artifacts/c03-fixtures/o_dir_6.png`
（EXIF 方向 6 的普通图，320×192）与 `datasets/raw-samples/_DSC3505.NEF`（NIKON Z fc，
5568×3712，方向 1，decoder=8）。每次闭环前把应用数据目录整体改名挪走，从 r0 基线开始。

| 步骤 | 期望 | 实测 | 结论 |
| --- | --- | --- | --- |
| 打开（普通图） | 状态栏出现 ordinary 320×192 且首帧上屏 | `帧=320×192 r0 1.9ms 快照=597389cf137e`；截图舞台极值 `(0,255)` | pass |
| 打开（NEF） | 状态栏 raw 5568×3712 且首帧上屏 | `帧=1791×1194 r0 300.5ms`；截图 mean=59.0、极值 `(0,241)`（三花猫那张） | pass |
| 全图曝光 | 值改变并成一次修订 | `ev=1.0` | pass |
| RAW 色温／色调 | 两项都改到 | `temp=0.20 tint=-0.10` | pass |
| 先裁剪 | 裁后尺寸进成片 | 普通图成片 `240×140`、NEF `747×436`（源 5568×3712） | pass |
| 再做渐变 | 局部曝光解禁并生效 | `local_on=True`、`local=0.5`，角标 `已保存 r6` | pass |
| 等「已保存」后退出 | 角标真的落定，进程由红钮关闭 | `saved_chip: 已保存 r6`（轮询到落定）；`quit: exit=0 click=True` | pass |
| 同位置重开 | 提示接回、三项值逐项一致 | `已接回第 6 版编辑`；`saved={ev:1.0,local:0.5}→now={ev:1.0,local:0.5}` | pass |
| 重开后再导出 | 几何与首次一致 | pass1=pass2：`240×140` / `747×436` | pass |
| 只改全局 | 裁剪尺寸与局部值不动 | `ev 1.0→2.0`，成片仍 `240×140`／`747×436`，`local=0.5` 不变 | pass |
| 只改裁剪 | 值不动、尺寸变 | `ev=2.0 local=0.5` 不变；成片 `240×140→170×120`、`747×436→529×374` | pass |
| 只改渐变 | 全局值不动 | `ev=2.0` 不变；`local 0.5→-1.0`（NEF `-0.95`） | pass |
| 原片未被改动 | 进出流程前后 SHA-256 一致 | 普通图 `e579d0ea…` 一致；NEF `96669d0f…` 一致 | pass |

口径边界（如实记录，不影响上面各行的可复核性）：

- 交互由脚本发出（AX action + CGEvent 鼠标/键盘），**不是真人肉眼判定像素**；
  画面可见性用截图 + 舞台亮度统计佐证（这正是抓出覆盖层黑底那条缺陷的手段）。
- 滑杆用"两点标定 + 真实拖动"设定，第一次操作会多付 2 个探针修订（普通图/NEF 各自
  落在 r6 而非 r4 就是这个原因）；判据比对全部取相对值，不受影响。
- 原生另存为走真面板，建议名 `lumicraft-r<修订>.png`，成片落回原片目录后立刻移进证据目录。


### W02 执行记录（Release 真 GUI，10/10 步通过）

样片 `o_canonical.png`（320×192，sRGB 自产夹具），闭环前把应用数据目录改名挪走，从 r0 起。

| 判据 | 实测 | 结论 |
| --- | --- | --- |
| 重开无历史 | `r=0`，点撤销后 `r=0 ev=0.0` 不变 | pass |
| 连续拖动仅一次撤销 | 一次拖动 `0.0→0.75` 只产生 `r0→r1`，一次撤销回到 `0.0` | pass |
| 重复同值不生修订 | 再拖回同一落点 `r 3→3` | pass |
| 取消恢复原显示且不保存 | 拖动中途按 Esc（两个读数都在 Esc 之后取：先按 Esc 立即读、再松手读）：`改前=0.75 Esc后=0.75 松手后=0.75`，`r 3→3`（不写库）——Esc 当场把滑杆回显到已确认值，松手也不再提交 | pass |
| 撤销／重做产生新修订并可恢复最新保存内容 | `commit=4 → undo=5 → redo=6`，重做后 `ev` 与提交时一致（1.25） | pass |
| 撤销后新提交清空 redo | 新提交后点重做：`r=8` 与 `ev=-1.25` 都不动 | pass |
| 前后同构图、仅显示不同、存档不变 | 对比期间尝试改值：`ev -1.25→-1.25`、`r=8` 不变；退出对比后仍可编辑 | pass |
| 全局与局部曝光互不串用 | 改全局 `-1.25→0.25`，局部 `1.55→1.55` 一字不动 | pass |

取证口径（重要）：**WebKit 不把 `disabled` 映射到 `AXEnabled`**，"按钮灰没灰"用 AX 读不出来，
所以以上全部改成"点下去是否真的无效 / 值与修订是否真的不动"的功能性判定。

### W03 执行记录（Release 真 GUI，13/13 步通过）

故障注入：`LUMICRAFT_VERIFY_FAULT=archive-write`（SQLite `BEFORE UPDATE` 触发器）。
从干净存档开始，因此第 1 版是 INSERT 会落库、第 2 版是 UPDATE 必失败——
正好构成"已有存档、这一版写坏"的真实场景。

| 判据 | 实测 | 结论 |
| --- | --- | --- |
| 写入 A 并确认成功 | `已保存 r1` | pass |
| 状态不误报 | 第 2 版：`保存失败 r2 · service.archive.write_failed`（不是"已保存"） | pass |
| 换图遇失败留在当前页 | 点「打开照片…」被拦：`第 2 版保存失败…，可重试或放弃换图`，且**没有**开出文件面板（`sheets=0`） | pass |
| 取消离页恢复编辑 | 点「留下」后离页条消失、滑杆可用 | pass |
| 明确放弃可继续 | 再拦后点「放弃并继续」→ 文件面板真的打开（`sheets=1`） | pass |
| 放弃后取消换图不留冻结态 | 面板按 Esc 取消：离页条为空、滑杆可用 | pass |
| 导出不等保存 | 保存失败状态下仍出成片 `lumicraft-r2.png`（存在且非空） | pass |
| 退出遇失败留在当前页 | 点红钮被拦：`第 2 版尚未保存，可重试或放弃退出` | pass |
| 明确放弃后真退出 | 进程 `exit=0` | pass |
| 放弃不改写已保存版本 | 重开显示 `已接回第 1 版编辑`、`已保存 r1`——没落库的第 2 版没有把存档改成半截 | pass |


### W04 执行记录（Release 真 GUI，9/9 步通过）

| 判据 | 实测 | 结论 |
| --- | --- | --- |
| 切图 A→B→A 状态隔离 | A 存 `ev=1.25 r1`；打开 B 是全新基线 `ev=0.0 r0`；回到 A 仍是 `ev=1.25 r1` | pass |
| 同路径换内容（**同字节数 + 同 mtime**） | 用纯色重编码再插 `tEXt` 补齐到与原片完全相同的字节数，`os.utime` 抹回原时间戳 → 提示 `原片已变化：未按旧记录加载`，且不套用旧编辑（`ev=0.0`） | pass |
| 原字节放回可读回原编辑 | `已接回第 1 版编辑`，`ev=1.25` | pass |
| 源被删除时明确报告 | 会话进行中删掉原片 → 导出前重验拦住：`导出 #1 失败：io.open.not_found`，且**没有**留下成片文件 | pass |
| 未知 schema 可区分 | 用 `sqlite3` 直接把 `document_schema` 改成 99（不经应用）→ 提示 `存档不可用：archive.document_schema`，不静默降级成默认文档 | pass |
| 坏记录不被覆盖 | 上一条之后继续编辑并保存 → 库里 `COUNT(*)` 仍是 `1 → 1`，没有被半截新记录替换 | pass |

口径说明：`源删除` 不能用"重开一个不存在的路径"来测——原生文件面板根本选不出不存在的文件，
请求到不了应用。这里改走"会话进行中删源 ⇒ 导出前重验"这条真会读盘的路径，
而"打开不存在路径"本身由服务层 `unreadable_path_is_an_open_failure_not_a_missing_archive` 取证。

### W05 执行记录（Release 真 GUI，10/10 步通过）

样片 `_DSC3505.NEF`（5568×3712，方向 1）。方法与关键数值：

| 判据 | 实测 | 结论 |
| --- | --- | --- |
| 全幅基准可独立解码 | `5568×3712`，逐列亮度可算 | pass |
| 渐变过渡确实改变像素 | 列亮度差起点 1491、饱和点 4142（拖动 0.25→0.75 对应 1392→4176） | pass |
| 裁片必须是基准的子矩形 | 裁片 `2783×1857`，在偏移 `(0,0)` 处**逐通道最大误差 0** | pass |
| 先设渐变再改裁剪，端点不漂移 | 裁片内推算渐变起点 1488（与全幅 1491 差 3px） | pass |
| 扩大裁剪后端点仍钉住 | 扩大后 `3897×2599`（误差 0），起点推算 1490（差 1px） | pass |
| 保存重开后成片不变 | 两次导出**逐字节相同**（10326569 bytes） | pass |
| alpha 不参与颜色曲线 | 带 alpha 夹具裁片：先按 RGB 定位偏移 `(3,0)`，再要求该位置 alpha **逐像素相等** | pass |

探针口径（如实写明，避免被当成产品结论）：

- 端点比对用**绝对阈值 1 个码值**取过渡起点。第一版用"峰值的 5%"，在裁片里因为渐变
  没走到饱和（饱和点 4142 > 裁片宽 2783）而提前 55 列——那是算法artifact，不是几何误差。
- 画布拖动有偶发不生效，因此每一步都要求"真的产生新修订"，否则重拖一次并记录；
  不加这道保护时同一脚本会随机出现"渐变没测到"。

### W06 执行记录（服务层为主，真 GUI 交叉）

| 判据 | 证据 | 结论 |
| --- | --- | --- |
| 预览与导出跑同一份 op 列表、RGBA8 逐通道误差 0 | `lumicraft-service/tests/composition_pixels.rs` 5 条（含裁后坐标与取样窗口），`observation.rs::observation_never_changes_export_content` 6 条 | pass |
| 入队后改图／撤销／切图不影响输出 | `matrix_e2e::v14_export_survives_draft_and_source_switch_during_run` | pass |
| 替换源报源变化、不留成片 | 服务层 `export_reverifies_source_before_execution`；GUI 侧 W04「会话中删源 ⇒ `导出 #1 失败：io.open.not_found` 且无文件」 | pass |
| 目标同名拒绝且旧文件不变 | `v18_existing_target_and_alias_are_never_overwritten`（哨兵字节不变） | pass |
| 原片别名拒绝 | `v18b_source_alias_is_refused_at_acceptance`（接纳点 `target_is_source`）+ `v18` 发布阶段兜底 | pass |
| 导出只使用接纳时的确认状态，不含活跃草稿 | `observation::cancelled_draft_leaves_no_archive_record`；GUI 侧 W03「保存失败仍能导出」与 W05「重开逐字节一致」 | pass |
| 跨目标 imaging_id 相同、plan_id 不同 | `v16_cache_keys_cover_source_edit_and_target` | pass |

W06 的"用已接纳的绘制前二进制 RGBA8 比较"这条只能在服务层做（GUI 里拿不到那份缓冲），
所以这里明确写成**服务层证据 + GUI 交叉印证**，不冒充成 GUI 步骤。

### W07 执行记录（Release 真 GUI 采样，5 轮 × 完整闭环）

样片 `_DSC3505.NEF`（5568×3712）。每轮都是"杀进程 → 冷开 → 导航生产页 → 开片 →
100%／适窗／改曝光／切裁剪 → 导出与切视图重叠 → 连续拖动 → 退出"，共 5 轮；
内存由后台线程每 200ms 采一次 `footprint`-等价 RSS（主进程 + WebKit 子进程），
共 855 个采样点。脚本 `~/Developer/tools/uiauto/c04_w07.py`、补测 `c04_w07b.py`、租约与驻留 `c04_w07c.py`。

| 指标 | 样本 | 实测 | 口径 |
| --- | --- | --- | --- |
| 冷启动 → **首页**可交互（与 C03 V22 同定义） | 5 | p50 **3007ms**，p95/max 3023ms | 只等首页按钮出现，不含导航到生产页；C03 V22 基线 3307ms，同量级 |
| 冷启动 → 生产页可交互 | 5 | p50 5136ms，max 5155ms | 多出的 ~2.1s 是"点进生产页 + 页面模块加载"，不是回归 |
| 选片 → 首帧上屏（状态行出现 `帧=`） | 5 | p50 4729ms | 含原生文件面板里逐层导航，**不能**与 C03 的直接路径对比 |
| 服务侧 RAW 首帧渲染 | 5 | 296.6–303.8ms（状态行字段） | 这才是显影本身的耗时，与 C03 量级一致 |
| 热态操作（100%／适窗／曝光／裁剪，各 5 次） | 20 | 全部 `settled=true`（p50 1315–1339ms） | **不与 C03 的暖请求 p50=921ms 对比**：该数值由脚本自身固定等待（下拉选择 + 状态栏轮询）主导，不是渲染耗时；可比的只有下一行的服务侧字段 |
| └ 服务侧出帧耗时 | 20 | 100% 视图 41.9–44.8ms；适窗／曝光／裁剪 111.5–129.7ms | 状态行 `帧=… rN <ms> 绘制=<ms>`；绘制（送显调用）0–1.0ms |
| 导出与切视图重叠 | 5 | 2552–2566ms | **含确认原生另存为面板**，是上界，不可与 C03 的 924ms 对比。同一脚本在 14:22 那轮（未走面板的分支）为 387–399ms，与 C03 的"提交导出后立刻切视图"同定义；两轮口径不同，因此本行只作"重叠期间不卡死、仍能出帧"的判定，严格同口径对照留作后续 |
| 空闲 RSS | 5 | 主进程 ~922MB，Web ~139MB | 打开 NEF 后停手即采 |
| 峰值 RSS | 855 采样 | 主进程 **2227.6MB**（p95 2161.8MB），Web 235.9MB | 出现在"5568×3712 RAW 全幅 + 导出"重叠期间 |
| 预算／IO 拒绝 | — | **空**（`budgetOrIoRejections: []`） | 5 轮没有出现 `ResourceBudget` 拒绝、没有未归因错误条 |
| 停手落在最终值 | 4 次连拖 | `1.0→1.5→2.0→2.5` 每次显示值=目标值，seq 10/13/16/19 单调、修订 28→31 递增，停手后 seq 22、值仍 2.5、角标 `已保存 r31` | 相对口径（见下） |

与 C03 V22 的逐项对照（C03 数字取自归档证据
`archive/2026-12-02-establish-macos-image-pipeline/implementation/verification.md` V22 行）：

| 项 | C03 V22 | C04 | 可比性 |
| --- | --- | --- | --- |
| 冷开→可交互 | p50 3307 / p95 3325ms | p50 3007 / p95 3023ms | **同定义**（等首页控件出现），C04 略快 ~9% |
| 选中→首帧 | p50 2210ms | p50 4729ms | **不同锚点**：C04 从"点打开照片"起算，含原生面板逐层导航；不可比 |
| 暖请求 | p50 921 / p95 995ms | 脚本 1315–1339ms（服务侧 42–130ms） | 不可比（两侧都被脚本等待主导），改用服务侧字段作基线 |
| 重叠窗口 | ≈924ms | 2552–2566ms（含面板确认）／387–399ms（不含） | 见上表口径行 |
| 冷开后 app RSS | ≈477MB | ≈922MB | 同为 0.2s 墙钟采样，但 C04 这一格是在**已开 NEF 并停手**后采，C03 是冷开窗口内；不宣称回归 |
| WebContent RSS | ≈515–555MB | ≈139MB | 归属集合不同（是否含其它辅助进程未知），**只登记不比较** |
| 重叠峰值 app | ≈1.93GB（p95 1.57GB） | 2.23GB（p95 2.16GB） | 同量级；C04 峰值出现在"RAW 全幅 + 导出编码"，且 C04 每个编辑动作还要落一次 SQLite |
| 预算拒绝 / 未归因错误 | 未记录到空 | `budgetOrIoRejections: []` | C04 侧 5 轮零命中 |

**预算租约与有界缓存驻留（GUI 侧实采，`c04_w07c.py`，62 次采样）**：先前只报"无拒绝"是不够的，
tasks.md W07 要求把租约与缓存驻留也分列出来。桌面页的「诊断」按钮走 `prod_diagnostics`，
它本来只把 JSON 回给前端；实测 `#diag` 里的文本**不进 AXStaticText**，读屏取不到，
因此让同一份快照落一行 `production.jsonl`（事件名 `diag`）后再采。NEF 会话的实测值：

| 租约／计数 | 空闲 | 导出与切视图重叠（峰值） | 导出落定后 |
| --- | --- | --- | --- |
| `source` | 24,238,625 B | — | 24,238,625 B |
| `work`（线性工作图） | 330,694,656 B | 330,694,656 B | 330,694,656 B |
| `previewFrame` | 0 | 0 | 0 |
| `encode` | 0 | **25,527,654 B** | 0（已归还） |
| `exportSlot` | 0 | **1** | 0（已归还） |
| `ipcCopy` | 0 | 0 | 0 |
| `peakWork` / `peakFrame` | 330,694,656 / 12,226,560 B | 同左 | 同左 |
| `rejects` | 0 | 0 | 0 |
| 缓存驻留 `cache.bytes` | 330,694,656 B | — | 330,694,656 B |
| 缓存计数 | hits 2 / misses 1 / inserts 1 / evictions 0 / skipped 0 | — | hits 4 / misses 1 / inserts 1 / evictions 0 / skipped 0 |

读法与如实登记的两点：

- Work 租约 315.4 MiB 与"5568×3712 线性 RGBA32F 工作图"逐字节对得上，
  `cache.bytes` 与之相等 ⇒ **驻留确实由缓存持有**（不是又一份拷贝）；导出期间新增的
  `encode` 24.3 MiB 与 `exportSlot=1` 在任务落定后都归零，租约没有泄漏。
- **`ipcCopy` 全程为 0**：生产链路的视口帧走二进制 IPC，但该租约kind在这条路径上从未被申请。
  这与 C03 §17 的分账口径不一致，属于**记账缺位**而非性能问题，记为交给 C05/C06 的观察点，
  不在本 change 里顺手放宽判据。
- 采样暴露并修掉一处真缺陷：`CacheStats.bytes` 永远是 0（驻留记在 `WorkCache` 的私有字段上，
  `stats()` 返回的是另一份从未更新的计数）。改为单一来源并加回归
  `cache::tests::stats_report_resident_bytes_not_always_zero`。修之前 `cache.bytes` 报 0，
  修之后与 Work 租约相等——诊断数字以前是不可信的。

结论：C04 相对 C03 **没有可判定的启动或渲染回归**（同定义的冷开还略快），峰值内存高约
15%，且新增的每编辑一次即写一次存档是 C05/C06 需要盯的预算点。以上都不是发布指标。

两条重要的口径修正（第一版判据本身是错的，如实登记）：

- **"停手落在最终值"不能用绝对阈值 + 未标定拖动来判**。`raw_drag_slider` 按轨道比例落点，
  实测有 ~1.24× 增益，拖到 2.5 落在 3.1 ⇒ 第一版 10 轮全报 `False`。改成①用已两点标定的
  `drag_slider`，②断言只看相对量（seq 单调不回退、修订号只增、显示值等于最后一次目标值）
  之后全绿。**这既不是产品缺陷也不该记成缺陷**——它是探针自己的误差。
- **冷启动必须与 C03 同口径才可比**。原脚本把"导航到生产页"算进 startup，得 5136ms，
  拿去和 C03 V22 的 3307ms 比会得出"慢 55%"的错误结论。补测 `c04_w07b.py` 只等首页按钮，
  得 3007ms。

采样边界（不能声称的部分）：以上全部是**脚本侧单调时钟与墙钟采样**，不是屏幕呈现时间
（缺帧计数，见 §3）；RSS 是整机采样值，不含 GPU/IOSurface 占用。峰值 2.2GB 记为
C05/C06 需要盯的预算风险，不在本 change 里当作已通过的性能目标。

## 5. 任务 3.2 复跑（GUI 修正之后）

§1 的门禁是在 `b8922ca…7cd8922` 这五处真 GUI 修正**之前**跑的，按最终代码重跑一次全量门禁
（HEAD `0a21efe`，日志 `artifacts/c04-verification/gate-final.log`）。第 7 处缺陷
（诊断缓存驻留）在其后的 W07 实采中发现，故 §5 之后又跑了一轮，见 §5b。

```bash
./scripts/check.sh        # 日志 artifacts/c04-verification/gate-final.log
```

| 步骤 | 实测 | 结论 |
| --- | --- | --- |
| hygiene（洁净度、无大文件、无本地产物入库） | ok | pass |
| `cargo fmt --check` | ok | pass |
| `cargo clippy --workspace --all-targets -- -D warnings` | ok | pass |
| `cargo test --workspace` | 21 个测试目标合计 **295 passed / 0 failed**（含新 `exit_export_injection` 4 条、`edit_session` 11 条、`matrix_e2e` 13 条） | pass |
| `node --test apps/desktop/src/region.test.js` | **17 passed / 0 failed**（较 §1 增加 `previewTarget`／`savePending`／`historyEnabled` 3 条，正是 §4 的 5、6、3 号缺陷的回归用例） | pass |

**22 条 ignored 的处理（3.2 明确要求"不把 ignored 计为通过"）**：默认口径下被跳过的
22 条按目标分布为 `lumicraft-io` lib 3、`fixtures_e2e` 2、`pipeline_e2e` 1、`raw_e2e` 9、
`raw_reference_e2e` 6、`matrix_e2e` 1，§1 已用对应的 `--ignored` 专项命令**逐条实跑并记录**，
因此这里不把它们当作通过证据，只当作"已用专项命令覆盖"的登记。

## 5b. 第 7 处缺陷修复后的最终门禁（工作树 = `0a21efe` + 缓存诊断修正）

W07 的租约实采暴露 `CacheStats.bytes` 恒 0（§4 第 7 条）与诊断无落盘出口，两处修改后重跑：

```bash
./scripts/check.sh        # 日志 artifacts/c04-verification/gate-final2.log（归档收口后再跑一次：gate-final3.log，同样全绿）
```

| 步骤 | 实测 | 结论 |
| --- | --- | --- |
| hygiene / fmt / clippy `-D warnings` | 全 ok | pass |
| `cargo test --workspace` | **296 passed / 0 failed / 22 ignored**（新增 `cache::tests::stats_report_resident_bytes_not_always_zero`） | pass |
| `node --test apps/desktop/src/region.test.js` | 17 passed / 0 failed | pass |
| Release 重编 + W07c 复跑 | `c04_w07c.py` **10/10 步通过**，`gui/w07c-budget-cache.json`、`gui-automation/w07c-final.log` | pass |

重编之后那 22 条 ignored 不能沿用 §1 的旧结果，逐条以 `--ignored` 重跑（日志同目录 `rr-*.log`）：

| 步骤 | 命令 | 实测 | 结论 |
| --- | --- | --- | --- |
| RAW 后端 | `cargo test -p lumicraft-io --test raw_e2e -- --ignored --test-threads=1` | 9 passed / 0 failed，18.32s | pass |
| RAW 对照 | `cargo test -p lumicraft-io --test raw_reference_e2e -- --ignored --test-threads=1` | 6 passed / 0 failed，8.32s | pass |
| 夹具端到端 | `cargo test -p lumicraft-io --test fixtures_e2e -- --ignored` | 2 passed / 0 failed | pass |
| 管线端到端 | `cargo test -p lumicraft-io --test pipeline_e2e -- --ignored --test-threads=1` | 1 passed / 0 failed，105.72s | pass |
| io 定向单测 | `cargo test -p lumicraft-io --lib -- --ignored` | 3 passed / 0 failed | pass |
| 服务矩阵 RAW | `cargo test -p lumicraft-service --test matrix_e2e -- --ignored` | 1 passed / 0 failed | pass |

合计 **9+6+2+1+3+1 = 22**，与门禁里的 ignored 数一一对上，无一条以"被跳过"充当通过。

## 6. 矩阵「必测交错与取证」逐条覆盖核对

tasks.md 的验收矩阵在 W01–W07 之外还有一节**必测交错**条目。逐条对到证据，并写清证据层级
（`GUI`=真 Release 界面、`服务`=集成测试、`单元`=纯函数）；没有 GUI 证据的**不冒充** GUI 结论。

| 交错条目 | 证据 | 层级 | 结论 |
| --- | --- | --- | --- |
| W01/W04 两类样片各登记非默认全局值、裁剪矩形、端点、局部 EV；等「已保存」退出后重开逐项比对 | W01 表 `saved={ev:1.0,local:0.5}→now={ev:1.0,local:0.5}`、`已接回第 6 版编辑` | GUI | pass |
| 分别修改后三类仍可独立编辑；再导出并独立核对尺寸及内容锚点 | W01「只改全局／只改裁剪／只改渐变」三行 + 重开导出 `pass1=pass2`；内容锚点由 W05「两次导出逐字节相同」承担 | GUI | pass |
| 同一路径保存 A、确认替换并保存 B，再交替恢复原字节，均命中各自记录 | W04「同路径换内容（同字节数 + 同 mtime）」+「原字节放回可读回原编辑」 | GUI | pass |
| 坏记录与不兼容记录须验证保存入口无法覆盖 | W04「未知 schema 可区分」+「坏记录不被覆盖」（`COUNT(*) 1→1`） | GUI | pass |
| 无档打开不保存、不造历史；不编辑即可直接换图或退出 | W02「重开无历史」（点撤销值与修订都不动）；`edit_session::detached_session_never_traps_the_user_on_leave`、`unattached_service_still_edits_and_exports_without_persisting` | GUI + 服务 | pass |
| 取消草稿后迟到确认无效 | `gesture::cancel_restores_confirmed_state_and_blocks_late_commit`、`observation::draft_frames_are_invalidated_by_the_next_state_change` | 服务 | pass |
| 确定性阻塞保存 N、确认 N+1 后请求离页；旧回执不得放行 | [09 号文档](09-pending-save-loop-and-injection-evidence.md) + `lib.rs::leave_poll_never_reports_free_while_dirty`、`only_a_settled_leave_verdict_allows_the_window_to_close` | 服务 + 单元 | pass |
| 失败留页并测重试、取消离页与明确放弃 | W03 全表（9/9 行里含拦下、留下、放弃、重试后仍能导出） | GUI | pass |
| 移除未开始写入的记录，不回滚已提交事务 | `exit_export_injection::export_failure_is_attributed_to_the_task_not_to_the_photo` 与 `archive_crash::killed_after_commit_recovers_the_committed_revision`（已提交事务保持） | 服务 | pass |
| 第二个持有同一数据目录的真实进程必须被拒且不改库；强杀首进程后可再开 | `archive_crash::second_process_is_refused_without_touching_the_database`（子进程返回 `busy`、库文件字节不变；随后 `drop(holder)` 再开命中 r3） | 服务（真进程，但"强杀"由释放锁模拟） | pass（边界已注明） |
| W05「前」取消草稿且禁编辑、前后取片位置一致 | W02 对比行（改值无效、修订不动）+ `observation::before_keeps_composition_and_writes_nothing`、`observation_never_changes_export_content` | GUI + 服务 | pass |
| 整图工具按约定返回缩放及平移；覆盖非零裁剪原点与小于视口的裁后图 | `region.test.js`（适窗忽略 pan、100% 平移取片、DPR 1/2 同位置同坐标、小图整图不拿画布当裁片）+ `composition_pixels::cropped_and_graduated_frame_matches_full_lossless_output_bit_for_bit`（非零原点） | 单元 + 服务 | pass |
| 裁剪取整与手势失效规则 | `region.test.js`「起点向下、终点向上」「越界夹回、退化与非有限拒绝」 | 单元 | pass |
| 导出只使用接纳时确认状态；迟到对话框不得替另一张照片接纳 | `composition_pixels::export_freezes_confirmed_revision_and_ignores_active_draft`、`matrix_e2e::v14_export_survives_draft_and_source_switch_during_run`；GUI 侧 W03「保存失败仍能导出」 | 服务 + GUI | pass |
| 会话仍用旧字节预览时，导出重验拒绝被替换的原片并把错误归属原任务 | `exit_export_injection::frames_from_a_replaced_session_cannot_paint_the_new_photo`、`export_failure_is_attributed_to_the_task_not_to_the_photo`；GUI 侧 W04「会话中删源」 | 服务 + GUI | pass |
| 用绘制前二进制 RGBA8 比较，至少一个局部锚点变化、半透明样本 alpha 不变 | `composition_pixels`（逐通道最大误差 0、alpha 逐像素相等）——GUI 拿不到该缓冲，已在 W06 注明 | 服务 | pass |
| 跨目标 `imaging_id` 相同、`plan_id` 不同；单改裁剪或有效渐变改变成像身份 | `matrix_e2e::v16_cache_keys_cover_source_edit_and_target`、`v16b_crop_and_local_change_identity_not_the_develop_cache` | 服务 | pass |
| C03 V11 的 RGB ≤1、alpha 精确基线仍保留 | 该基线在 C03 归档 spec 内，本次 `raw_reference_e2e` 6 条与 `pipeline_e2e` 复跑未破坏（§1 末表） | 服务 | pass |
| W07 阻塞 A、排队 B/C；只执行 A、B 被替换、A 结束后 C 恰执行一次 | `preview::one_in_flight_one_replacable_pending`、`old_token_cannot_displace_the_running_task` | 服务 | pass |
| C 入队后注入旧会话、旧视口、同上下文较小序号的迟到请求，均在调度前拒绝 | `lib.rs::stale_viewport_and_edit_generation_are_refused`、`matrix_e2e::v15_late_frames_and_errors_are_rejected_then_recovered`、`frontend_view_generation_is_authoritative_after_view_switch_and_source_change` | 服务 | pass |
| 同内容重开／取消草稿使旧帧和旧错误失效 | `exit_export_injection::a_cancelled_draft_invalidates_its_frame_and_its_late_error`、`matrix_e2e::v20_late_cancel_keeps_published_bytes` | 服务 | pass |
| 分列各进程 RSS、**预算租约**与**有界缓存驻留** | RSS 主进程 / WebContent 两列（0.2s×855 点）；租约与驻留由 `prod_diagnostics` 落盘 `production.jsonl` 后在 GUI 侧连采 62 次（数值见 W07 节的租约表），服务层同口径另有 `v17_budget_and_busy_reject_then_resources_return` | GUI + 服务 | pass |
| 无法归属的读数如实记录 | 峰值 2.2GB 出现在"RAW 全幅 + 导出编码 + 存档写"并发窗口；进程内可对上账（work 315.4MiB + encode 24.3MiB），**平台解码器与 WebContent 的内存不可归属**（`memoryScope` 字段自己就这么声明） | GUI | 已登记 |

**采出来但没被本 change 掩盖的两处缺位**：`ipcCopy` 租约在生产链路上从未被申请（记账缺位，
不是性能问题，交给 C05/C06 的观察点）；`prod_diagnostics` 原先只把 JSON 回给前端、
`#diag` 又不进 AXStaticText，等于"有观测、无复核出口"——本轮改为同时落 `production.jsonl`，
W07 的租约项才成为可复跑证据。
