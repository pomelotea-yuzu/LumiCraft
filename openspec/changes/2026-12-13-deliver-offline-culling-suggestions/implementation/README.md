# C28 · 实施交付与证据索引

> 状态：**核心实现、定向验证与 C28-03 Release 真 GUI 主串（10/10）完成；C28-01 全类质量仍未签通过**。
> 按 D5/提案止损门分列直接取证、可复用证据、未测／受阻；不代签 C23/C24。
> 实施于工作树，未提交、未归档、未推送（按 T12）。证据原件在 `artifacts/c28-verification/`（不入库）。

## 判据 → 结果 → 证据

| 判据 | 结果 | 证据 |
| --- | --- | --- |
| T01 标签盘点（眼） | 通过 | `artifacts/c28-verification/t01-label-registry.md`：单人睁/闭眼 ANON、摘要、预标、依据；环境 `environment.json` |
| T03 单人供应者探针 | 通过 | `artifacts/c28-verification/t03-eye-probe.md`：产品桥 rev3/76，闭眼 0.196/0.159 vs 睁眼 0.442/0.341；`tests/c28_eye_real_probe.rs` 1/1 |
| C28-01 闭眼类（正式入口） | 通过（debug 构建，本机） | `artifacts/c28-verification/t09-quality-table.md`；`tests/c28_quality_table.rs` 1/1：闭眼命中、睁眼完成不命中 |
| C28-01 模糊/过曝/相似 | **未通过（缺预标正例/对照）** | 授权图集无已登记的正中大面积过曝正例、失焦/浅景深成对对照、合法相似对端；按止损门不签、不以合成图代签 |
| C28-02 身份与时序 | 通过（定向） | `tests/c28_culling_flow.rs` 4/4；`culling/state.rs` 单测 6/6；`culling_controller.test.js` 4/4：停止早于回票、重查换 run、显隐复验、单页在途/ACK、换组失效、完成/未判区分 |
| C28-03 资源与故障分支 | 部分（定向，非真机） | 四道资源门/阶段交接/取消握手的纯逻辑与源票三分支在 `rules.rs`/`source.rs`/`flow.rs` 单测覆盖；真机账本与独占等待窗口未取 |
| C28-03 Release 真 GUI 主串 | **通过（10/10）** | `artifacts/c28-verification/gui/run/gui.json`：同一 Release 二进制 sha `417957e2…`、960×640 frame、断网未自启、显式启动、在办时回大图发起整组交付、落定后理由可见（`选片建议 1：single_face.both_eyes.aperture_low` / `已检查`）、原入口比较可进可退、成片 3 张读回；脚本 `gui/c28_gui.py`，截图 `gui/screenshot/grid_badges_zoom.png` |
| 门禁 | 通过 | `./scripts/check.sh` 全绿：hygiene、fmt、clippy -D warnings、`cargo test --workspace`、212 node tests |

## 验证构建身份与离线启动

- 本机：macOS 27.2.1（26B131）、Apple Silicon arm64；SDK CommandLineTools（Swift 6.4.2，无完整 Xcode）。
- Release 候选：`artifacts/c28-verification/build-identity.json`，git `2b42c49`，二进制
  `artifacts/c28-verification/bin/lumicraft-desktop-proto`（sha `417957e2…`），
  构建命令 `cd apps/desktop && CARGO_TARGET_DIR=../../artifacts/c28-verification/build-target npm run build:release`。
  真 GUI 主串抓出并修复 7 个前后端接线缺陷（req 包封、后台执行复归、复验版本回执、
  视图登记、徽标可见性与可访问性），均在同构建上复跑 10/10。
- 供应者：`c28.eye.vision.rev3.c2|c28.input.v1`；规则 `c28.rules.v1`；输入 `c28.input.v1`。
- 定向/真样片复跑（需授权本机样片，不入仓）：
  - `cargo test -p lumicraft-service --lib culling::`
  - `cargo test -p lumicraft-service --test c28_culling_flow`
  - `LUMICRAFT_C28_CLOSED_SAMPLE=<闭眼> LUMICRAFT_C28_OPEN_SAMPLE=<睁眼> cargo test -p lumicraft-service --test c28_quality_table -- --ignored --nocapture`
  - `LUMICRAFT_C28_CLOSED_SAMPLE=<闭眼> LUMICRAFT_C28_OPEN_SAMPLE=<睁眼> cargo test -p lumicraft-service --test c28_eye_real_probe -- --ignored --nocapture`

## 改动落点

- 规则/几何/代理/源票/状态/编排：`crates/lumicraft-service/src/culling/{rules,proxy,source,state,eyes,analyze,flow}.rs`。
- 服务编排与工作区失效接入：`src/culling_flow.rs`、`src/lib.rs`（字段/初始化/代次重置）、`src/session_flow.rs`（换组失效）。
- 原生桥：`crates/lumicraft-service/culling_eye_bridge.m` + `build.rs`（与既有 Vision 桥同归档，弱链接）。
- 桌面命令：`production/culling.rs`（分配意图/启动/状态/停止/视图/复验/分页/ACK/能力）+ `production.rs`/`lib.rs` 登记。
- 前端：`culling_controller.js`（纯状态，4 测试）、`culling_view.js`（薄 DOM 投影）、`production.js`/`production.html` 接线，`scripts/check.sh` 登记新测试。
- 定向测试：`tests/c28_culling_flow.rs`、`tests/c28_quality_table.rs`、`tests/c28_eye_real_probe.rs`。

## 止损与后续（按提案，不自行扩项/降标）

1. **C28-01 全类质量**：T01 先于规则输出补登模糊/过曝/相似的正例与易混淆对照（ANON + 摘要 + 应命中/应完成不命中/允许不判 + 依据 + 合法对端），再由同一正式入口补取；缺新增授权素材则按 R09 报告缺口并请用户决定，不采集、不合成、不代测。
2. **Release 候选与 GUI 主串**：已完成（见上）；若后续改动影响展示映射，按 D5 用 `gui/c28_gui.py` 在同候选复跑，不把旧账本转签新包。
3. **C28-03 真机资源账本**：GUI 主串用 `LUMICRAFT_C32_TRACE=1` 从正式入口取了任务账本；独占等待窗口与阶段屏障的确定性分支仍由定向测试承担，未在真机单独取峰值证据，不冒充整机性能（归 C23）。
4. 本 Change 不自行提交/归档/推送；C23 整机性能与 C24 同包放行仍归各自负责。
