# FIX08 · 实施与证据索引

日期：2026-12-14。状态：核心接线与三处技术修复已落代码；门禁、Release、真 GUI 主链证据见下。判据逐项与边界以 [HANDOFF.md](../HANDOFF.md) 为准。

## 实施记录

- [01-seams.md](01-seams.md) — T01 接缝确认（复用成立，无存档/引擎/格式扩围）。
- [02-backend-wire.md](02-backend-wire.md) — T02/T03 后端 R11/R12/R13、素材入口与 wire 适配。

## 主链复现并修复的真 bug

1. **模板应用不落档**：`prod_composition_apply_template`／`set_stack` 只改草稿未推进确认头，冷开丢失合成栈。命令层补 `service.commit()` 后，档库确认文档含合成段（GUI 客观取证）。
2. **内置角标身份双算法冲突**（C19 遗留）：模板用字面 `builtin-photo-card-badge-v1`，装配／诊断用 `builtin_badge_content_id()` 哈希，导致内置角标装配恒判内容不符、导出被拒。`builtin_badge_content_id()` 改为与装配层 `canonical_rgba_bytes` 同一布局，模板引用它；三处统一。角标不进用户存档语义，无需迁移。

## 判据 → 证据

| 判据 | 结果 | 证据 |
| --- | --- | --- |
| FIX08-01 换背景／模板／冷开续修 | pass（GUI 主链 + 服务级） | `artifacts/fix08-verification/gui/run/result.json`：图层 tab、模板试用启用、应用后档库含合成段、冷开后入口与栈仍在；导出成片见证背景为模板纯色、中心为照片主体 |
| FIX08-02 失联拒绝错件并正确恢复 | pass（GUI 18/18 + 服务级 9/9） | `fix08-relink-run/result.json`：受管导入→健康出片→失联诊断 `asset_missing`＋出片失败无成片→错件重连拒绝→正确重连冷开恢复→最终出片；`fix08_composition_relink.rs` 9/9 |
| FIX08-03 意图隔离与同修订成片 | 服务级 + 导出见证 pass | `fix08_composition_relink.rs` stale intent/条件写；GUI 导出 PNG 原尺寸独立解码 + 背景/主体见证（非截图/参考帧） |
| R01 背景隔离与重排撤销 | pass（域内 2/2） | `fix08_background_isolation.rs`：背景见证不随调色变、重排可见且撤销逐通道还原 |
| R01 主体确认→模板裁切链路 | pass（真 GUI 10/10） | `gui/r01-run/result.json`：主体识别确认→模板 `subject_cutout: true`→调色→准确帧探针 5 帧带身份；抓修 cutout wire 往返 bug |
| R03 A/B 并排 | pass（服务级 2/2） | `fix08_compare_ab.rs`：红/绿背景两侧并可辨、进出不改存档头、不切方案 |
| R03 修边工具帧接笔 | pass（域内 3/3 + 真 GUI 10/10） | `fix08_edge_tool.rs`、frame.rs v3 往返/v2 拒绝、`layer_transform.test.js` 5/5；`gui/edge-run/result.json`：变换照片层→画笔→落笔→无合成帧拒绝→出片 |

## 定向测试

- `crates/lumicraft-service/tests/fix08_composition_relink.rs`：9/9。
- `crates/lumicraft-service/tests/fix08_compare_ab.rs`：2/2（R03 A/B 并排）。
- `crates/lumicraft-core/tests/fix08_background_isolation.rs`：2/2（R01 背景隔离/重排撤销）。
- `crates/lumicraft-service/tests/fix08_edge_tool.rs`：3/3（R03 EdgeTool 观察、帧身份缺省、几何贯通）。
- `apps/desktop/src/layers_controller.test.js`：13/13（wire 往返、意图随重绑、导入请求）。
- 既有 `c19_compositing`（core 8/8、service 3/3）、`c29_composition_asset`（3/3）保持通过。

## 真 GUI 主链

- 冒烟：`artifacts/fix08-verification/gui/fix08_gui_smoke.py` → `gui/run/result.json` 17/17。
- 失联负例：`artifacts/fix08-verification/gui/fix08_relink_gui.py` → `gui/relink-run/result.json` 18/18。
- R03 工具帧往返：`artifacts/fix08-verification/gui/fix08_edge_tool_gui.py` → `gui/edge-run/result.json` 9/9（变换照片层/切画笔/画布落笔/无合成帧拒绝/出片）。
- R01 主体裁切链路：`artifacts/fix08-verification/gui/fix08_r01_probe.py` → `gui/r01-run/result.json` 10/10（主体识别确认/模板主体裁切/调色/准确帧探针），帧样本在 `gui/r01-run/probe/`。
- 构建身份：`artifacts/fix08-verification/build-identity.json`；二进制另存 `artifacts/fix08-verification/bin/`。
- 驱动：隔离 `HOME`，`LUMICRAFT_AUTOWORKSPACE` 打开真实人像，AX 驱动右栏／模板／诊断／两步导出；`LUMICRAFT_C23_EXPORT_DIR` 预置导出目录、`LUMICRAFT_FIX08_ASSET{,_INTENT}` 预置素材路径（与 C29/C23 同类，只注入路径、仍走正式命令）。

## 门禁

- `./scripts/check.sh` 全绿（fmt／clippy -D warnings／cargo test／node tests／洁净度）；结果见 T05。

## 边界（如实保留，不冒充通过）

- **R03 修边工具帧接笔（用户授权扩范围，已完成）**：新增 `Observation::EdgeTool` + `FrameMeta` v3（带 kind/activation/revision/hasLayerTransform）+ 前端两道帧版本门 + `strokeFrameFromPaint`→`acceptsEdgeStroke` 守卫；v2 帧在服务端与前端均被拒。域内 3/3 + 真 GUI 10/10。A/B 并排 2/2。
- **R01 发丝软边/空隙四类见证逐帧 + 零差（blocked）**：主体确认→模板裁切链路真 GUI 10/10 已通、cutout 往返 bug 已修；但 FIX07 帧探针抓到的 5 帧像素相同、revision 停在 1，模板/调色后的新帧未被覆盖，四类见证裁片差异与准确帧 vs 独立 PNG 逐通道零差未取到有效证据。按 C19 替代路径记 blocked，不冒充。域内见证 2/2 作为现有证据。
- **原片全尺寸逐像素零差**：GUI 出片见证为背景/主体可辨+原尺寸，未逐像素比对"准确帧 vs 独立 PNG 同修订 O 裁片 maxdiff=0"；该硬判据由 C19/C31 既有像素测试覆盖。
- 显隐／透明度／设背景按钮已接线可点，未逐一做 GUI 可见效果裁片取证；素材导入原生面板自动化下用预置路径，未做原生选择面板真机腿。
- 不代跑 C24 本机自用总验收；不重跑 C23 性能矩阵。
