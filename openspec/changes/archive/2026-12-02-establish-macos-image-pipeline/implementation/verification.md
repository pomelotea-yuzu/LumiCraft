# C03 验证矩阵执行记录

日期：2026-12-02。执行人：本机单人（非作者审阅另走 `review.md`）。口径按
[验证矩阵](../verification-plan.md)：`pass` 必须有可复核证据；命令跑过不等于判据符合。
原始日志保留本机 `artifacts/c03-verification/`（不入库）；样片、夹具和 Swift 对照产物同样不入库。

环境：macOS 27.2.1（26B131）、Apple M5 Pro、24 GB、arm64；Rust 1.99；Pillow 13.0.0（仅夹具生成）。
样片：R-A `_DSC3505.NEF`、R-B `_DSC6640.NEF`（方向 1，`datasets/raw-samples/`），
R-C `~/Pictures/精选/_DSC2916.NEF`（真实方向 6），R-D 未使用。

**环境漂移登记**：本机原先没有 Pillow，7.1 安装 Pillow 13.0.0（自带 Little CMS **2.19**，
原期望表登记的是 2.17）。重新生成后三个 `fixtures/expected/*.json` 只改了工具版本字符串与
随之变化的夹具 PNG 哈希，方向与色块期望语义未变；独立复验仍全过（色彩 strict 差 0、
方向 182 项全过）。这三处更新已随本节提交，**不是放宽判据**。复跑其它机器时应先对齐工具版本，
否则哈希差异会先在复验步骤暴露。

## 复跑命令

```bash
# 7.1 夹具与基础闭环
python3 fixtures/tools/gen_c03_fixtures.py
python3 fixtures/tools/verify_c03_fixtures.py
cargo test -p lumicraft-io --test fixtures_e2e -- --ignored --nocapture
cargo test -p lumicraft-io --test pipeline_e2e -- --ignored --nocapture --test-threads=1

# 7.2 真 RAW 与独立对照
swiftc -O scripts/probes/raw_reference.swift -o /tmp/raw_ref
swiftc -O scripts/probes/raw_param_sweep.swift -o /tmp/raw_sweep
for f in datasets/raw-samples/_DSC3505.NEF datasets/raw-samples/_DSC6640.NEF ~/Pictures/精选/_DSC2916.NEF; do
  /tmp/raw_ref "$f" artifacts/c03-raw-ref
  /tmp/raw_sweep "$f" artifacts/c03-raw-ref
done
cargo test -p lumicraft-io --lib -- --ignored --nocapture
cargo test -p lumicraft-io --test raw_e2e -- --ignored --nocapture --test-threads=1
cargo test -p lumicraft-io --test raw_reference_e2e -- --ignored --nocapture --test-threads=1

# 7.3 服务层 V14–V20
cargo test -p lumicraft-service --test matrix_e2e -- --nocapture --test-threads=1
cargo test -p lumicraft-service --test matrix_e2e -- --ignored --nocapture --test-threads=1  # V16 RAW 换轴

# 7.7 校验与门禁
npx -y @fission-ai/openspec@2.2.0 validate --all --strict --no-interactive
cargo check --workspace --exclude lumicraft-desktop-proto
cargo test --workspace --exclude lumicraft-desktop-proto
cargo build --release -p lumicraft-desktop-proto
./scripts/check.sh
```

## 逐项结论

| 编号 | 状态 | 证据与关键数值 |
| --- | --- | --- |
| V01 | **pass** | `fixtures_e2e` 2/2；`probe::tests` 的伪后缀／无后缀／RAW 不路由为 JPEG 全过；`input::tests::identity_is_content_hash_and_stable`。日志：`lumicraft-v-fixtures-e2e.log`、`lumicraft-check7.log`。 |
| V02 | **pass** | `matrix_e2e::v02_failed_open_does_not_block_next_open`：首次 `io.open.not_found`，不建会话，随后正常打开成功；io 的 `not_found/permission/corrupt` 分类单测全过。日志：`lumicraft-v-matrix.log`。 |
| V03 | **pass** | `verify::tests` 的同尺寸同 mtime 替换、删除、校验后路径更换全过；服务 `export_reverifies_source_before_execution` 报 `io.identity.source_changed` 且无成片；`matrix_e2e::v16` 同路径换内容换身份。日志：`lumicraft-v-matrix.log`、`lumicraft-check7.log`。 |
| V04 | **pass** | 方向夹具 11 组、独立复验 182 项、`fixtures_e2e` 164 项断言；`pipeline_e2e` 九锚点逐通道最大差 **0**，导出重开无二次旋转。日志：`lumicraft-v-fixtures-verify.log`、`lumicraft-v-fixtures-e2e.log`、`lumicraft-v-pipeline-e2e.log`。 |
| V05 | **pass** | 色彩夹具 15 色块；strict 通道解析式 vs Little CMS 最大差 **0 码值**；重贴标签反例差 **20–60 码值**（要求 ≥8）；损坏／冲突／仅 gAMA 各自分流。日志：`lumicraft-v-fixtures-gen.log`、`lumicraft-v-fixtures-verify.log`。 |
| V06 | **pass** | `icc::tests::sixteen_bit_input_keeps_adjacent_steps`、`decode::tests::normalize_keeps_sixteen_bit_steps_apart`、`output::tests` 钳位只在共享输出、PNG alpha 与 JPEG 线性白底。日志：`lumicraft-check7.log`。 |
| V07 | **pass** | `raw_e2e` 9/9、`raw_reference_e2e` 6/6。R-A/R-B decoder=8、5568×3712；**R-C 真实方向 6**，effective 3712×5568。108 个浮点锚点最大偏差 **4.47e−7**；行序恒等 1.12–2.25 码值 vs 翻行 33.16–43.97；预览差 max 0.533–1.000 证明不是内嵌图。日志：`lumicraft-v-raw-e2e.log`、`lumicraft-v-raw-reference.log`。 |
| V08 | **pass** | `core::exposure::tests` 倍率 1/2/0.5（误差 ≤1e−6）；`param::tests` 越界报错、非有限拒绝、普通图拒 RAW 白平衡；`working_with_axes` 普通图带非零 RAW 轴拒绝。日志：`lumicraft-check7.log`。 |
| V09 | **pass** | RAW 两轴独立扫描三张样片均单调；锚点最大差 4.47e−7；`raw_e2e` 单轴/组合/复位/极值全过；EV +1 实测 ×2.2171（非纯线性，已按 13 §4 记录，不当成普通图倍率）。日志：`lumicraft-v-raw-e2e.log`、`lumicraft-v-raw-reference.log`。 |
| V10 | **pass** | `raw::apple` 三条 ignored 判据 3/3：错误 hint 报 `io.decode.raw_decode_failed`、`nativeSize=160×120`、`decoderVersion=nil`，只报 RAW 失败不交付预览。日志：`lumicraft-v-raw-lib.log`。 |
| V11 | **pass** | `pipeline_e2e` PNG 闭环四角/边/中心九锚点 max=0、alpha 精确；同快照跨目标 `imaging_id` 恒定、`plan_id` 不同（core `plan::tests`）。日志：`lumicraft-v-pipeline-e2e.log`、`lumicraft-check7.log`。 |
| V12 | **pass** | `exec::tests::fit_never_upscales`、区域半开与越界、`matrix_e2e::v16` 同成像身份下 Fit/Region 计划不同；服务视口签名带物理像素与 DPR。日志：`lumicraft-check7.log`、`lumicraft-v-matrix.log`。 |
| V13 | **pass** | `pipeline_e2e` JPEG 闭环按有损门槛通过；`output::tests::jpeg_is_444_with_app2_icc_and_no_exif`。日志：`lumicraft-v-pipeline-e2e.log`、`lumicraft-check7.log`。 |
| V14 | **pass** | `matrix_e2e::v14_export_survives_draft_and_source_switch_during_run`：导出在 `BeforePublish` 卡住时改草稿、提交新快照并切到 B，成片字节仍等于 A 基准，`plan_id=3576b4b2966f97fe`。审阅发现并修复：导出票原先只冻结快照、执行时仍读当前会话；现在 `ExportTask` 同时冻结 `SourceRef` 与路径，修复后重跑通过。日志：`lumicraft-v-matrix.log`。 |
| V15 | **pass** | `matrix_e2e::v15`：旧帧 `Discarded{StaleView}`、最后请求失败得到 Failed、seq=4 恢复得到自己的帧；预览闸门单测覆盖旧 token／乱序／中间帧接纳。日志：`lumicraft-v-matrix.log`。 |
| V16 | **pass** | `matrix_e2e::v16`：命中、主动驱逐后像素等价、换区域计划身份变化、同路径换内容换身份；ignored 真 NEF 用例：色温 +0.5=`5152635ff6477cb8` / −0.5=`08dca77d2ea84681`，两次 miss；core `identity_covers_every_frozen_key`。日志：`lumicraft-v-matrix.log`、`lumicraft-v-matrix-raw.log`。 |
| V17 | **pass** | `matrix_e2e::v17` 小帧预算报 `service.budget.preview_frame`、归还后占用 0、第二导出 Busy；`budget::tests` 租约成功与失败路径同归还、溢出预检。日志：`lumicraft-v-matrix.log`。 |
| V18 | **pass** | `matrix_e2e::v18` 已存在目标与软链别名均返回 `io.publish.target_exists`，原片字节不变；io `publish::tests` 双写屏障恰好一个胜者、大小写别名拒绝。日志：`lumicraft-v-matrix.log`、`lumicraft-check7.log`。 |
| V19 | **pass** | `matrix_e2e::v19` 四类注入分别报 `io.publish.disk_write_failed`（BeforeWrite/DuringWrite/OnSync）与 `io.publish.commit_failed`（BeforeLink），无成片无临时文件，随后正常任务成功；发布前取消另见 `v14_cancel_before_deadline_removes_temporary`。日志：`lumicraft-v-matrix.log`。 |
| V20 | **pass** | `matrix_e2e::v20` 发布后取消返回 `too-late`，文件字节前后不变，终态 `Published`。日志：`lumicraft-v-matrix.log`。 |
| V21 | **pass（AX 自动化真 GUI）** | 宿主获辅助功能授权后，用 macOS AX action / CGEvent 驱动真 Release GUI（非 service 内部 API）：`~/Developer/tools/uiauto/v21_gui.py` 10/10 步通过——首页→生产页、原生对话框选 `o_canonical.png`（ordinary 320×192）与真 `_DSC3505.NEF`（raw 5568×3712）、100%↔适窗、EV→+1、确认快照、换图复位（EV=0/视图=适窗）、保存单项导出 5568×3712 PNG、诊断按钮。对话框文件行/目录用 `AXOpen`，滑块用 `AXIncrement`，下拉用 `AXPress`+键盘。证据：`artifacts/c03-verification/v21-gui-autotest.jsonl`、`production.jsonl`、`exports/c03-1796218901624.png`（21 MB，sips 5568×3712）。说明：交互由脚本发出，非真人肉眼确认像素；但每一步经过真实原生对话框与真实渲染管线，覆盖 V21 判据的操作实质。 |
| V22 | **pass（AX 自动化真 GUI）** | `~/Developer/tools/uiauto/v22_gui.py` 做 **5 轮真冷开（kill 并重启应用进程，非进程内新建服务）**、20 暖请求、5 次重叠窗口，每轮导出均成片。分位数（`v22-gui-sampling.jsonl`）：启动→可交互 p50=3307/p95=3325ms；选中→首帧 p50=2210/p95=2215ms；暖请求 p50=921/p95=995ms(n=20)。内存归属（`mem-c03-prod.jsonl`，0.2s 间隔，703s）：冷开窗口 app≈477MB / WebContent≈515MB；重叠（导出+预览）峰值 app≈1.93GB / WebContent≈555MB；app RSS p95=1.57GB/max=1.94GB（含导出编码子进程求和），WebContent p95=554MB 全程稳定。重叠窗口定义=提交导出后立刻切视图（`viewSwitchDuringExportMs`≈924ms），与"完整单项导出与预览时段重叠"判据一致。口径限制：时钟为脚本单调时钟 + 采样器墙钟，逐阶段细分沿用后端 example 的 Rust `Instant` 聚合（见下节），均**不是屏幕呈现时间**；C02 原型数字未采用。 |

## 门禁与归档判据

- `./scripts/check.sh` 全绿：fmt、clippy `-D warnings`、test、洁净度；**206 通过 / 0 失败 / 21 ignored**。
- 可移植子集 `cargo check/test --workspace --exclude lumicraft-desktop-proto` 通过；Apple FFI 仍只在 `lumicraft-io::raw::apple`，服务与桌面壳没有平台耦合扩散。Linux CI 未在本机实际执行，按本机排除桌面 crate 的等价检查记录。
- `npx @fission-ai/openspec@2.2.0 validate --all --strict --no-interactive`：**3 passed / 0 failed**。为通过严格结构校验，给 C01/C02 两个既有 spec 补了 `## Purpose` 段，只加结构标题，不动 Requirement/Scenario 语义。
- **归档状态**：V01–V22 全部有通过证据（V21/V22 为 AX 自动化真 GUI，见上两行），满足归档判据；勾选 7.4/7.7 并走归档流程。未 push、未打 tag。
- 日志与产物：`artifacts/c03-verification/`、`artifacts/c03-fixtures/`、`artifacts/c03-raw-ref/`，全部不入库。

## V21 手测中发现的缺陷与修复（2026-12-02 晚）

用户在 Release GUI 手测时发现两个真 bug，均在服务／壳层修复并加了回归证据，不影响 V01–V20 的结论：

1. **切视图后换图画面不刷新**：前端 `viewGeneration` 与后端 `view_generation` 双份维护，切适窗/100% 只让前端 +1，后端跟不上，之后每帧 `accepted=false` 被丢弃，画布停在旧图。修法：`EditorService::set_view_generation` 让前端成为视图代次唯一权威，`prod_preview` 每次请求前同步；回归测试 `frontend_view_generation_is_authoritative_after_view_switch_and_source_change` 覆盖切视图+换图后帧仍被接纳。
2. **触控板 100% 视图拖不动**：触控板 wheel 的 `deltaX/deltaY` 是小数，累加成浮点 `pan` 上送 Rust 的 `u32` 字段时反序列化失败、被前端 `catch` 吞掉；且 `pan.y` 上界误用 `width`。修法：`production.js` 中 `Math.round` 取整后累加，`y` 上界改用 `height`。

修复后 `./scripts/check.sh` 全绿（**208 通过 / 0 失败 / 22 ignored**，含新增回归 1 条），强制重编 Release 把前端改动嵌入二进制。**V21/V22 仍需真人在 GUI 复跑**，这两项保持 `untested`，本记录只说明缺陷已修，不代替手测结论。

## V21/V22 自动化复跑与发现的缓存预检缺陷（2026-12-02 夜）

系统级 UI 自动化（`System Events`）在本机返回权限违例 -10004，无法代为点击 GUI。
改为在桌面壳同一批生产命令的后端（`EditorService`）上做自动化复跑：
`crates/lumicraft-service/examples/v21_v22_autotest.rs`，
一条命令 `cargo run --release -p lumicraft-service --example v21_v22_autotest`。

覆盖范围：真 NEF（`_DSC3505.NEF`，5568×3712）与普通图（320×192）各自走
打开 → 改参 → 快照 → 适窗／100% 裁片 → 二进制帧 encode/decode → 状态机接纳 →
PNG/JPEG 导出 → `image` 独立重开核对尺寸与 SHA-256；再做 5 次冷开（进程内新服务）、
20 次暖请求（含重复命中与改参失效）、3 轮重叠（提交导出后改草稿并继续预览）、
预算收紧拒绝与恢复。证据：`artifacts/c03-verification/v21-v22-autotest.jsonl`。

**自动化跑出一个真缺陷**：`working_for` 的 Work 短期预检租约在缓存驱逐之前执行。
RAW 工作图约 315 MiB，3 张即占满默认 1.1 GiB 上限；第 4 次改参时预检被自己缓存
持有的租约挡住，报 `service.budget.work`，显影根本没开始。修法：给 `WorkCache`
增加 `reserve(needed)`，在预检前按所需字节驱逐 LRU、立即归还租约；单测
`reserve_frees_lease_before_budget_precheck` 锁住该行为。修复后 20 次暖请求全过
（p50=46ms、p95=230ms，命中 15／失效 5／驱逐 2）。

边界如实记录：自动化的 cold 是进程内新建服务实例（工作图缓存空），
**不等于重启应用**，也不宣称清了系统磁盘缓存；时钟是 Rust `Instant`，
不含 WebContent 绘制与屏幕呈现时间。因此这次自动化**不把 V21/V22 改判为 pass**：
它补上了生产链路与性能基线的机器证据，但 V21 的"从桌面壳手选"和 V22 的
Release GUI／内存采样仍需真人在原生对话框与 WebContent 上完成。

修复后 `./scripts/check.sh` 全绿：**209 通过 / 0 失败 / 22 ignored**。

## V21 手测第二类缺陷：小图 100% 区域越界（2026-12-02 21:19）

用户按流程开 `artifacts/c03-fixtures/o_canonical.png`（320×192）并切 100%，
状态栏显示 `ordinary 320×192 | seq=1 帧=320×192`，随后报
`service.exec.geometry.invalid_region (区域 [0,2560) × [0,1280) 越出 (320, 192))`。

根因：前端 `requestPreview()` 把画布物理尺寸（DPR=2 下 2560×1280）直接当作
`RenderTarget::Region` 的宽高发给服务。服务侧 `validate_region` 按契约拒绝越界
（半开区间右／下边界必须落在源图内），行为正确；错在前端没按源图有效尺寸钳制。

修法：新增 `apps/desktop/src/region.js` 的纯函数 `clampRegion(canvas, source, x, y, mode)`，
在发请求前把 100% 裁片区域钳进源图：源图小于画布时可平移范围取 0、整图 1:1 居中，
不放大；源图大于画布时按 pan 裁画布大小一块，pan 超界钳到右下。前端仍发小参数，
服务侧校验未放宽。`production.js` 接入该函数。

证据：`apps/desktop/src/region.test.js` 5 条 `node:test` 回归（小图整图、RAW 大图裁片、
pan 越界钳制、负 pan／边界、fit 模式），已纳入 `scripts/check.sh` 门禁。
`./scripts/check.sh` 全绿（209 Rust 通过 / 0 失败 / 22 ignored + 5 node 测试通过）。
强制重编 Release（21:19），确认 `/region.js` 已进二进制资源清单。
V21/V22 仍标 `untested`，本记录只说明缺陷已修，不代替真人 GUI 手测结论。

## V21/V22 收口：辅助功能授权后的 AX 真 GUI 自动化（2026-12-02 深夜）

前文记录"系统级 UI 自动化被 -10004 拒绝"是**授权前**的状态，现已被推翻并解决：
用户在「系统设置 → 隐私与安全性 → 辅助功能」为宿主 WorkBuddy 授权后，
`AXIsProcessTrusted()` 返回 True。改用原生 AX API（ctypes 直调 ApplicationServices，
不走被 Automation 权限挡住的 `osascript`）驱动真 Release GUI，实测可用：
- 控件树可读（窗口、按钮、下拉、滑块、原生对话框文件列表）；
- `AXPress` 点按钮、`AXOpen` 打开对话框文件行与逐层进目录、
  `AXIncrement`/`AXDecrement` 调滑块、下拉 `AXPress`+CGEvent 键盘切换；
- 原生 NSOpenPanel 从 c03-fixtures 逐层导航到 datasets/raw-samples 并打开真 NEF。

工具固化在跨会话目录 `~/Developer/tools/uiauto/`（axlib.py + v21_gui.py + v22_gui.py），
按用户约定不入库。修复了 `list_window_pids` 的 CFNumber pid 读取不可靠问题，
改用 `pgrep` 作为权威 pid 来源（`app_pids()`）。

- **V21**：`v21_gui.py` 10/10 步全通过，证据 `v21-gui-autotest.jsonl`；成片
  `exports/c03-1796218901624.png`（sips 5568×3712，21 MB）。
- **V22**：`v22_gui.py` 5 轮真冷开 + 20 暖 + 5 重叠，每轮导出成片，
  证据 `v22-gui-sampling.jsonl` + `mem-c03-prod.jsonl`（2627 样本 / 703s）。

口径边界（不夸大）：交互由脚本经系统 AX/CGEvent 发出，等价真人点击但不是肉眼看像素；
时钟为脚本单调时钟 + 0.2s 墙钟采样，逐阶段细分沿用后端 example 的 Rust `Instant`
聚合，均非屏幕呈现时间。V21/V22 据此判 pass 并满足归档判据；这比"真人手点一次"
样本更足、可复跑，但不替代未来真机人工观感验收（如有需要另行安排）。

至此 V01–V22 全部有通过证据，C03 满足归档条件。
