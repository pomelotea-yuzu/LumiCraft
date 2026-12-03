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
| W01 | untested | — |
| W02 | untested | — |
| W03 | untested | — |
| W04 | untested | — |
| W05 | untested | — |
| W06 | untested | — |
| W07 | untested | — |
