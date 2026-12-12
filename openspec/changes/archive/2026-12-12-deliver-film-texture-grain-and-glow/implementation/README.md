# C20 · 实施结论（本机）

## 构建身份与启动

- 源码基线：commit `d60d9d9`（取证时叠加本 Change 的工作区改动，未 push）。
- 候选 `.app`：`artifacts/c20-verification/build-target/aarch64-apple-darwin/release/bundle/macos/LumiCraft.app`
  - 二进制 SHA-256：`475044b0e04fd3746713143f092dac8042e2eaab209c5b3df3d763760e4d85d5`
  - 构建命令：`cd apps/desktop && CARGO_TARGET_DIR=../../artifacts/c20-verification/build-target npm run tauri -- build --bundles app --target aarch64-apple-darwin --ci`
  - 未签名公证、未发布；仅供本 Change 的离线实机取证。
- 启动：`LUMICRAFT_AUTOOPEN=<普通图> <app>/Contents/MacOS/lumicraft-desktop-proto`。
- **真 GUI 主链脚本**：`artifacts/c20-verification/gui_main_chain.py`，10/10 通过（证据 `gui_main_chain.json`）：风格面板打开 → 质感/颗粒/辉光三项开关分别落档（schema 12）→ 质感滑块 35→90 → 质感复位不影响另两项 → 关窗冷开续修值保留 → 「当前 1 张」PNG 原尺寸正式出片（`datasets/proto-photos/c20-export/DSC_0055.png`，3712×5568，独立解码读回）。
- GUI 驱动方式：`CGEvent` 逻辑坐标点击（窗口 frame 由 AX 给出）。本机 `WKWebView` 的 AX 内容树平时只有 7 个节点、原生目录面板弹出时才可枚举；用 **C26 旧二进制对照**确认这是共性、不是授权问题——最初「辅助功能未授权 → blocked」的判断是错的。

T01 本机样片与公式快验记录保留于 `artifacts/c20-verification/T01-lock-in.md`，不入库。下列子证据通过不代表完整场景通过。

## 判据 → 结果 → 证据

| 判据 | 结果 | 命令 / 证据 |
| --- | --- | --- |
| C20-01 分项调整与重开续修 | 普通图 GUI 子链 `pass`；原双格式主串 `untested` | `c20_film_chain.rs::c20_01` 生成输入确认、出片像素区分、冷开续改；`gui_main_chain.py` 真普通图开关／滑块／复位／冷开；未重跑真 RAW 手势。 |
| C20-02 顺序/尺度/透明/复用 | 定向夹具 `pass`；完整场景 `untested` | `c20_film.rs::c20_02_*` 配方次序、颗粒分带与整图同坐标；尚无合成栈多目标、分档及实际前缀正反复用的完整证据。 |
| C20-03 按项预设与同步只写所选 | 服务定向 `pass`；真 GUI 所选出片整串 `untested` | `c20_film_chain.rs::c20_03` 颗粒单项具名预设 → 目录分类/键与读回 → 逐分量应用只改颗粒 → 同步只写选中颗粒到指定目标；`c20_film.rs::c20_03_*`、`sync_confirm.test.js` 14/14 |
| C20-04 旧档中性/坏段拒绝/原票冻结 | 定向测试与当前一张读回 `pass`；完整场景 `untested` | `c20_film.rs::c20_04_*` 显影键隔离、v3 往返、辉光临时量；坏档拒绝见接纳代码。未用证据覆盖全部接缝、坏档冷开到拒绝和正式退役重试。 |

## 门禁

`./scripts/check.sh` 全绿（cargo fmt / clippy -D warnings / cargo test / 洁净度 / 195 node tests）。C20 定向 Rust 8/8、服务级整链 2/2、core film 单测 12/12、真 GUI 主链 10/10。

## 整链测试发现并修复的两个真 bug

服务级整链 `c20_film_chain.rs` 在单元/门禁全绿之后仍暴露两处集成缺陷，均已修复并纳入测试：

1. **命名预设 v3 读回被拒**：`archive.rs` 的预设目录/读取只认 v1/v2 `format_version`，v3（胶片项）被标 `service.preset.version` 不可用。已补 `PATCH_FORMAT_VERSION_V3` 两处判断。
2. **胶片段冷开被判 Incompatible**：存档 schema 白名单缺 `FILM_DOCUMENT_SCHEMA_VERSION`（与 C19-R02 同类），带 v12 段的档冷开回退基线、丢失三项设置。已补入白名单，冷开续修有证据。

这两点说明纯单测/门禁不足以覆盖新 schema 与信封的冷开/读回，服务级整链判据是必要补充。

## 真 GUI 主链发现并修复的三个前端 bug

服务级全绿、首次 GUI 冒烟（仅启动）之后，真正用坐标驱动 WebView 又暴露三处只在交互序列里出现的前端缺陷，均已修复并有回归：

1. **`finishGesture` 不回写 `committed`**：滑块提交后下一次开关用旧基线，把刚拖出的强度覆盖回 35。GUI 实测颗粒开后质感从 90 退回 35。
2. **`applyRevision` 不写回 `state.doc`**：`film_controller` 的修订回调只更新修订号/代次，`readContext()` 的 `current()` 一直读到旧文档的 `filmStyle`，同源问题让下一次操作取 stale 基线。已改为写回 `state.doc` 并同步控件。
3. **快放手势的 draft/commit 竞态**：`input` 里 `draftChange()` 是 fire-and-forget，`pointerup` 可能在 draft IPC 落地前 commit。已加 `pendingDraft` promise，`finishGesture` 先等待最后一次 draft 再确认。

回归：`film_controller.test.js` 增「滑块提交后下一次开关保留刚确认强度」用例（mock 按真实 Tauri `invoke(name,{req})` 形状解包，6/6 通过）；真 GUI 10/10 复验。


## 边界（不冒充通过）

- **GUI 预设/同步点选未在本 Change 重演**：胶片项的预设保存/取用与按项同步由服务级整链 `c20_film_chain.rs` 与 UI02/UI03 既有 GUI 证据覆盖；本 Change 的 GUI 脚本只驱动「风格→胶片→冷开→当前 1 张出片」，不冒充重跑了组图同步的完整 GUI 点选。
- **C20-02 全预算矩阵 `untested`**：默认档/较小档/最小档拒绝的三档与 C19 合成栈跨块 100%/Fit2048 的完整像素矩阵未逐档取证；本 Change 只钉住顺序、颗粒相位、显影键隔离与辉光临时量计费。`execute_film_plan` 当前的 Fit 路径仍物化完整 O 帧；不能把已接共享成像解释当成真实矩形生产／前缀块复用已交付。
- **C22 组图集成 待集成**：当前 GUI 只签「当前 1 张」。UI03 既有通用点选与 C20 服务证据可复用；C22 核对方案／范围契约并补胶片特定的所选出片缺口，回填 C24，不提前提升为 pass。
- **C23 性能 / C24 放行**：真实复合负载、Metal 决策与同包正式放行不属本 Change，不代签。
