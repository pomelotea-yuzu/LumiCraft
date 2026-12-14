# FIX08 · T02/T03 后端与 wire 实施记录

日期：2026-12-14。状态：R11/R12/R13 与本机素材入口已落代码，定向测试通过。

## R12 · 完整成像身份核同

- `core/composition.rs` 新增稳定常量 `COMPOSITION_INPUT_INTERPRETATION = 1` 并导出；模板引用它，不再用裸 `1`。
- `service/compositing.rs` 的 `RawLayerAsset` 增 `interpretation`／`operator_version`／`source_kind`，`matches_ref()` 按 **摘要＋宽高＋解释＋算子＋来源** 逐项核同；内建来源按 `builtin` 串，文件来源按 `file`。
- `resolve_composition_binding`、`composition_layer_status`、`relink_*` 全部改用 `matches_ref`（同摘要异形状拒）。
- provider 按解码实况填三项身份，不再只回 content_id。

## R13 · 有界读取与分配前计费

- `composition_asset.rs::load` 改为一次 `take(len+1)` 有界读到独占暂存，读中增长／缩短以 `asset_changed` 拒；压缩字节在分配前租。
- 解码／转换（RGBA8）与线性样点（f32）工作区在分配前按峰值一并 `try_acquire`，与压缩租约重叠计入同一 `External` 预算。
- 装配层的样点租约保持（随票移交到最后持有者），provider 内的工作区租约随函数返回释放，二者职责不重叠。

## R11 · 重连条件落库与一致发布

- `relink_composition_asset_intent(layer_id, locator, activation, variant_id, expected_revision, revision_token)`：
  捕获身份由调用方异步前固定；第一段在同一锁内核对 activation/variant/revision/token、冻结态与目标引用并取受检对象；锁外用受检引用验候选；第二段在同一锁内 `backup_gate` 许可下 `archive.save_exact_variant_checked` 按确切方案头条件写，成功后一并把账本 `publish_relocation`、确认镜像、修订与 `revision_token` 发布。条件冲突／过期／写失败全程不动旧头，不先报成功，已冻结票不换附件。
- 兼容入口 `relink_composition_asset`（无完整凭据）保留旧的 `publish_relocation` + 普通保存链，供隔离测试／诊断；生产命令只在四件身份齐全时走带意图版本。
- `prod_composition_relink` 请求增 activation/variantId/expectedRevision/revisionToken；`set_stack`／`apply_template` 增 activation 守卫。

## D2 · 本机素材入口

- `LocalFileCompositionProvider::import_asset(source, name)`：一次有界读外部文件 → 解码规范 RGBA → 算 content_id/byte_sha256 → 无覆盖发布到数据根 `composition-assets/<content前缀>.png` → 按新 locator 回读逐项核对；同字节幂等复用，异内容新对象不覆盖旧对象，来源路径不进引用。
- 新增 `prod_composition_import` 命令 + service `import_composition_asset` 转发；前端原生 `plugin:dialog|open` 选文件后传 path。

## wire 适配（T02）

- `layers_controller.js` 增 `stackFromWire`／`stackToWire`，在内部 `{content:{kind}}` 与 Rust Serde 外部标记 `{Photo|Solid|Image}` 之间转换；`contentKind` 兼容两形。
- 模板请求字段由 snake_case 改 camelCase（`subjectCutout`）；重绑请求带捕获意图。
- `production.js` 接入第三右栏模式「图层」，渲染层列表、显隐／透明度／背景、模板试用确认取消、导入／添加／替换／重定位、诊断；`style_controller.js` 的 `setPanelMode` 扩三模式并回调。
- 命名隔离：合成栈用 `state.doc.composition` + `layerController`，不碰 `state.composition`（那是构图回执）。

## 定向证据

- `crates/lumicraft-service/tests/fix08_composition_relink.rs`：8/8（R12 同摘要异形状/解释算子、R13 预算峰值/读定长、R11 过期拒绝/错件不改档/条件写一致发布、D2 导入幂等）。
- `layers_controller.test.js`：13/13（含 wire 往返、意图随重绑、导入请求）。
- 既有 `c19_compositing`（3/3）、`c29_composition_asset`（3/3）保持通过。
