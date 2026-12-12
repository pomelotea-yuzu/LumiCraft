# C19 · 背景、图层与模板 · 交接

日期：2026-12-12。状态：**核心能力已实现、域内判据已验、门禁全绿；真 GUI 主链与完整预算矩阵按边界保留为 blocked/untested**。不代签 C23／C24。

## 已交付

- 有版本合成栈（schema v11 / engine 0.12.0）：层 ID、类型（照片／纯色／图片）、显隐、整数透明度、等比变换、背景槽、规范素材引用、整体停用；旧档只读不改写，空段／停用完全旁路旧链。
- O 网格合成：主体覆盖在 S 乘一次 alpha 后随 taps 到 O，预乘 source-over 有序混合，目标取样／分带；透明输出走 RGBA，不启用原片不透明快路。
- 桌面材料：`layers_controller.js`（排序／显隐／透明度／变换／模板试用确认取消／素材诊断／重绑／停用，一次动作一次可撤销步，过期回执丢弃）、`layer_transform.js`（O 投影／等比缩放／修边工具帧身份守卫）；Tauri 五个合成命令。
- 出票：单张、兼容单张、批量（含非当前档）接纳与执行用同一 `compile_with_composition` 契约，C18 auto 与 C19 composition 附件随票冻结移交（修复 C19-R01）。
- 存档：确认栈随方案事务持久化，冷开恢复由服务集成测试验证（含 v11 进入 archive schema 白名单）。

## 证据索引

- 判据逐项结果与边界：[implementation/handoff.md](implementation/handoff.md)。
- 输入登记：[artifacts/c19-verification/probe/T01-conclusion.md](../../../../artifacts/c19-verification/probe/T01-conclusion.md)。
- Core 像素／身份夹具：`crates/lumicraft-core/tests/c19_compositing.rs`（7 项）。
- 服务事务／绑定夹具：`crates/lumicraft-service/tests/c19_compositing.rs`（3 项）。
- 桌面控制器：`apps/desktop/src/layers_controller.test.js`（10 项）、`layer_transform.test.js`（4 项）。
- 门禁：`./scripts/check.sh` 全绿；Release `cargo build --release -p lumicraft-desktop-proto` 通过；候选 `.app` 启动冒烟 5/5（`artifacts/c19-verification/gui.json`，`build-identity.json`）。

## 增量规范落点

- 新建 [photo-compositing](../../../specs/photo-compositing/spec.md)。
- 增量并入 [external-imaging-inputs](../../../specs/external-imaging-inputs/spec.md) 与 [macos-image-pipeline](../../../specs/macos-image-pipeline/spec.md)。

## 边界与未关闭项（如实保留）

1. **真 GUI 主链（T12）**：候选 `.app`（`fc4ac6d`）已构建，启动／可访问性冒烟 5/5（`artifacts/c19-verification/gui.json`）：app 存在、进程存活、窗口与控件渲染、无崩溃标记。但未完成「确认主体→羽化修边→换两类背景→改调色→冷开→唯一 Original PNG 与绘制帧零差」的 AX 手势主链，该步仍为 `blocked/untested`；桌面控制器／命令已就位，`production.js` 全量 UI 集成与真机手势未完成。
2. **A/B GUI 比较 / 冷开后再改值 / 导出按钮 AX**：未做真机，与 C18 同类项一致保留为 `untested`。
3. **D4 预算矩阵**：`F + max(E₁,…,Eₙ,P) ≤ 限额` 的具名拒绝、迟到准确帧准入、同包围盒不同笔迹暖块失效探针未取证；逐素材先租后分配与租约随票移交已实现，但不冒充完整预算判据通过。
4. **产品素材 provider**：仅内置角标与测试注入 provider 接通；真实档库＋本机定位 provider、真实格式解码与导入 GUI 不在此 Change。
5. 不代签 C23 性能收口与 C24 正式安装包放行。

## 接手点

- 真 GUI 主链：从 `production.js` 的右栏模式 tab 接入 `createLayersController`，用 `prod_composition_*` 命令；修边入口切 `c18-tool` 工具帧并经 `acceptsEdgeStroke` 守卫。
- 预算矩阵：在 `batch_export/accept.rs` 的接纳边界按附件字节做累计驻留核算，复用 C32 的账本事件与 D4 预留规则。
- 产品 provider：实现 `CompositionAssetProvider`，按存档方案层引用定位、限量读取、按方向／ICC 规范解码并重算内容摘要。
