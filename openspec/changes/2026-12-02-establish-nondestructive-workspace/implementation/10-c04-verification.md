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

## 4. 任务 3.1：验收矩阵（真 GUI，进行中）

待办：W01–W07 需在 Release 构建 + 辅助功能授权的 AX 自动化下逐行取证。
为让 W03 的「保存失败 → 离页被拦 → 重试／放弃」在真 GUI 上可确定性触发，桌面壳新增了
环境变量开关 `LUMICRAFT_VERIFY_FAULT=archive-write`（与既有 `LUMICRAFT_AUTOTEST` 同套路，
只在首次接入存档时把写失败触发器装进 SQLite），本节脚本用它取证。

### 真 GUI 复跑中发现并修掉的两处产品问题

1. **另存为默认落点**：`defaultPath` 原先只给文件名，面板于是停在"上次会话记住的目录"，
   真人看到的就是把成片写进无关目录。现在 `prod_open` 回 `sourceDir`，面板默认打开
   **原片所在目录**并带着 `lumicraft-rN.png` 建议名。
2. **Esc 丢弃草稿没有实现**：设计 §1 与 W02 都写了「Esc／pointercancel 丢弃草稿」，
   前端只接了 `pointercancel`——键盘用户按 Esc 什么都不会发生。已补 window 级 `keydown`，
   有活跃手势时整笔作废并回显已确认值。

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
| W01 | **pass（AX 自动化真 GUI + 截图）** | 见下方「W01 执行记录」。日志 `gui-automation/w01-run15.log`、步骤 jsonl `gui/w01-gui-autotest.jsonl`、截图 `gui/W01-*.png`、成片 `gui/{tag}-pass1/pass2/global-only/crop-only.png`。 |
| W02 | **pass（AX 自动化真 GUI，10/10 步）** | 见「W02 执行记录」。`gui-automation/w02-run4.log`、`gui/w02-gui-autotest.jsonl`、`gui/W02-during-compare.png`。 |
| W03 | **pass（AX 自动化真 GUI，13/13 步）** | 见「W03 执行记录」。`gui-automation/w03-run4.log`、`gui/w03-gui-autotest.jsonl`。故障由 `LUMICRAFT_VERIFY_FAULT=archive-write` 注入。 |
| W04 | **pass（AX 自动化真 GUI，9/9 步）** | 见「W04 执行记录」。`gui-automation/w04-run2.log`、`gui/w04-gui-autotest.jsonl`。 |
| W05 | **pass（AX 自动化真 GUI，10/10 步）** | 见「W05 执行记录」。`gui-automation/w05-run8.log`、`gui/w05-*.png`、`gui/w05-summary.json`。 |
| W06 | **pass（服务层为主 + 真 GUI 交叉）** | 见「W06 执行记录」。像素级逐通道比对在服务层 `composition_pixels`／`observation` 取证，GUI 侧由 W05 的子矩形检查与 W03／W04 的导出行为交叉印证。 |
| W07 | untested | — |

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
| 取消恢复原显示且不保存 | 拖动中途按 Esc：`改前=0.75 草稿中=0.75 取消后=0.75`，`r 3→3`（不写库） | pass |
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
