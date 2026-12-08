# FIX05 · 实施与验证摘要

## 判据 → 结果 → 证据

| 判据 | 结果 | 命令／证据 |
| --- | --- | --- |
| T01 旧端可归因复现 | pass | `artifacts/fix05-verification/t01/fix05_repro.rs`，`eddab65` 独立工作树运行 1/1；确认 A 后只切乙指针，旧 `export_begin/export_drive` 命中 B（首像素 R 0→132）。组合复现，不称旧 WebView IPC 实测 |
| T02/T03 清单与严格接纳 | pass | `crates/lumicraft-service/src/fix05_tests.rs` 5/5（`cargo test -p lumicraft-service --lib fix05_tests`）：旧裸请求／错范围／伪报当前／取消清单拒绝；单项换源只拒该项；严格查档按完整绑定与 token 命中 |
| T04/T05 面板与迟到回执 | pass | `apps/desktop/src/export_controller.test.js` + `export_ui.test.js` 共 15/15（`node --test src/export_controller.test.js src/export_ui.test.js`），DOM 桩从 `production.html` 的真实 `name` 构造 |
| T06 冻结前后 | pass | 同 5 条 Rust 测试：读快照前切乙得到 `variant.stale` 且其他项出片；相位握手停在冻结后、安装前切乙仍发布 A，与 A 参考首像素一致；甲上下文在终检前失效则整批拒绝 |
| T07 正式 Release 真 GUI | pass | 16/16，`artifacts/fix05-verification/t07/gui.json`；二进制 sha256 `f1a67167b24cb2f220dc821022a6c3ab44d5e62bb2663673891559f0ce9e1b0b`；清单显示「方案 A 正例 · 第 23 版」，批次 #1 发布，空目录恰一张 PNG，独立读回与 A 参考同尺寸、同首像素、同 sha256 |
| T08 门禁 | pass | `./scripts/check.sh`：fmt／clippy／cargo test／node tests／洁净度全绿 |

## 边界与未扩项

- C30 正式批项接入只取得可核对的 `prod_export_manifest → prod_export_begin` 契约与冻结票字段；未代签 C30 自身验收。
- 当前范围与独立 `prod_export` 的请求形状未改；兼容单张账本／镜像问题仍属 C30-R02。
- 真 GUI 只做一次两图正例；竞态、格式事件、长清单与多摘要／坏档反例由定向自动化覆盖，不重演历史矩阵。
- 未测或证据不足的旧项（B11/B12/L02、RAW 画笔专项等）不因本次改判。
