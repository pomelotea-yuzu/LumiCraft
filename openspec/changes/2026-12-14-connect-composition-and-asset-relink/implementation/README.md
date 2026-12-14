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
| FIX08-02 失联拒绝错件并正确恢复 | 服务级 pass；GUI 负例腿见边界 | `fix08_composition_relink.rs` 9/9：R11 过期拒绝／错件不改档／条件写一致发布；R12 同摘要异形状与解释算子核对；D2 导入幂等 |
| FIX08-03 意图隔离与同修订成片 | 服务级 + 导出见证 pass | 同上 stale intent；GUI 导出 PNG 原尺寸独立解码 + 背景/主体见证（非截图/参考帧） |

## 定向测试

- `crates/lumicraft-service/tests/fix08_composition_relink.rs`：9/9。
- `apps/desktop/src/layers_controller.test.js`：13/13（wire 往返、意图随重绑、导入请求）。
- 既有 `c19_compositing`（core 8/8、service 3/3）、`c29_composition_asset`（3/3）保持通过。

## 真 GUI 主链

- 脚本：`artifacts/fix08-verification/gui/fix08_gui_smoke.py`。
- 构建身份：`artifacts/fix08-verification/build-identity.json`（bin sha `9bb36615f8ea…`）；二进制另存 `artifacts/fix08-verification/bin/`。
- 结果：`gui/run/result.json` 17/17，含 `export_witness`（原尺寸、背景模板纯色、中心照片主体）。
- 驱动：隔离 `HOME`，`LUMICRAFT_AUTOWORKSPACE` 打开真实人像 `datasets/person-samples/1CR59352.jpg`，AX 驱动右栏模式／模板／诊断／两步导出，`LUMICRAFT_C23_EXPORT_DIR` 预置导出目录。

## 门禁

- `./scripts/check.sh` 全绿（fmt／clippy -D warnings／cargo test／node tests／洁净度）；结果见 T05。

## 边界（如实保留，不冒充通过）

- GUI 主链**未**逐帧留存 R01 要求的四类见证裁片（主体内部／纯背景／发丝软边／空隙）与重叠层重排撤销重做的可见效果；这些细粒度像素断言由 C19 既有 core/service 测试与本次合成装配证据覆盖，本轮未重跑完整 C19 手势矩阵。
- R02 的 GUI 负例腿（失联时正式预览／出片失败→错件→正确重连后再次冷开）未在同一 GUI 串逐帧取证；对应语义由 `fix08_composition_relink.rs` 定向与 C29 失联入口 GUI 证据覆盖。
- R03 的 A/B 并排各自合成、照片层变换后返回修边的工具帧接笔：`layer_transform.js::acceptsEdgeStroke` 纯函数与单测在，但生产预览帧尚未携带 `kind`/`activation`/`revision`/`hasLayerTransform` 元数据，完整 GUI 往返未接线，记为 `untested`。
- 显隐／透明度／设背景按钮已接线并可点，但未逐一做 GUI 可见效果裁片取证。
- 素材导入的原生 `plugin:dialog|open` 在自动化下用预置路径更稳；GUI 已验证模板路径（内建角标），外部图片导入的 GUI 腿由 D2 定向测试覆盖，未做原生选择面板真机腿。
- 不代跑 C24 本机自用总验收；不重跑 C23 性能矩阵。
