# C19 · 实施交接与判据结果

日期：2026-12-12。实现提交：本地工作树（未提交、未 push）。门禁 `./scripts/check.sh` 全绿（fmt + clippy -D warnings + cargo test + 189 node tests），Release `cargo build --release -p lumicraft-desktop-proto` 通过；候选 `.app` 已构建（commit `fc4ac6d`，`artifacts/c19-verification/build-identity.json`），启动冒烟 5/5。

## 交付概览

C19 把 C18 已确认主体覆盖接成**可编辑、可恢复、可出片**的合成栈：Core 定版本化栈与 O 网格合成数学，服务负责素材绑定／方案事务／出票冻结，桌面提供图层右栏控制器与画布投影模块。空栈／停用完全旁路旧链，显影键与旧档像素不变。

## 落点

- **Core**：新 `composition.rs`（栈、层、规范素材引用、内置角标、source-over、双线性预乘取样、整图／分带合成）；`EditDocument.composition` / `ImagingSnapshot.composition` + schema v11 / engine 0.12.0；`PlanStep::CompositionLayers` + `RenderPlan::compile_with_composition`；`local.rs::SubjectCutout` 复用 C18 源像素中心求值器；`exec.rs` 两阶段执行（S 裁切 → O 合成 → 目标取样／分带）。
- **Service**：新 `compositing.rs`（`CompositionAssetProvider` / 有界装配 / 主体依赖 fail-closed / 内置角标 / 素材诊断 / 重绑 / 模板）；`EditPatch::Composition` 入 gesture 权威链；单张与批量接纳、终态重试、冻结票都移交合成附件；`frame_is_opaque` 对合成返回 false（RGBA 分带）。
- **Desktop**：`layers_controller.js` + `layer_transform.js` 与测试；Tauri `production/composition.rs` 五个命令（模板预览／应用、状态、重绑、整栈补丁）。

## 判据结果（C19-01～04）

| 判据 | 结果 | 证据 |
| --- | --- | --- |
| C19-01 主体裁切换背景后继续调色 | **核心数学已验，真 GUI 主链未跑** | `artifacts/c19-verification/probe/T01-conclusion.md` 登记见证；`c19_compositing.rs` 的 `alpha_multiply_once_alpha_quarter` / `compose_background_under_cutout_photo` / `transparent_hidden_color_does_not_bleed`；主体裁切按 S 求值后 A=0.25。候选包启动/可访问性冒烟 5/5（`artifacts/c19-verification/gui.json`，commit `fc4ac6d`，app 存在、进程存活、窗口与控件渲染、无崩溃标记）。真机修边→换两类背景→改调色→冷开→唯一 Original PNG 与绘制帧逐通道零差：`blocked`（未在该包完成 AX 手势主链）。 |
| C19-02 模板可撤销可恢复、归属确切方案 | **域内已验，完整 A/B GUI 主链未跑** | service `c19_compositing.rs::template_apply_commits_and_cold_reopen_restores_stack`（应用→提交→冷开恢复层序/模板/主体开关）、`disabled_stack_preserves_layers_and_bypasses_binding`；JS `layers_controller.test.js` 10 项（排序/显隐/透明度/变换各一次补丁、纯色不接变换、模板试用取消不写档/确认一次、过期回执丢弃、素材诊断）；`layer_transform.test.js` 4 项（O 投影、等比缩放、手势一次确认、修边工具帧身份守卫）。另存 B/比较左右侧/离线进程冷开后再改值：未做真机，按边界记录。 |
| C19-03 失联可恢复、原票不换素材 | **装配与冻结域内已验，真右栏恢复短支未跑** | service `asset_binding_fail_closed_on_missing_provider_and_content_mismatch`（无 provider 明确失败、摘要匹配装配、隐藏层不强制读取）；接纳/重试/冻结票在 `submit_export`、`batch_export/accept.rs`、`retry.rs`、`execute_frozen` 一致移交 auto + composition（修复 C19-R01），`plan_id` 复核防换素材。真 GUI 移走素材→重绑短支与三入口出票屏障：`blocked`。 |
| C19-04 跨块执行、资源复用与预算 | **确定性夹具已验，完整预算矩阵未跑** | `c19_compositing.rs`（core 7 项）：分带=整图逐通道一致、A×覆盖只乘一次、层序差异、透明下藏色不混、身份含栈不含定位、停用旁路、模板展开；`compose_stack_on_o_band` 按全局 O 坐标不把块边当图边。小额度 `F+max(E,P)` 的具名拒绝与迟到准确帧准入矩阵、同包围盒不同羽化的笔迹暖块失效：`untested`，按 D4/评审边界保留，不冒充通过。 |

## 关键工程结论

1. **主体裁切消费者与局部筛选分离**：`SubjectCutout` 复用 C18 的覆盖+反选+有序笔求值，独立于 `is_effective()` 的三参数筛选；局部三项中性仍可裁切。签名取实际覆盖内容与每笔规范参数，不是 C18 包围盒签名（C19-R04）。
2. **透明语义**：主体裁切只在 S 乘一次 alpha，随后走形变/构图 taps；合成源-over 在预乘域累加、输出非预乘。A原片=0.5、覆盖=0.5 得 A=0.25（RGBA8=64）。合成启用时 `frame_is_opaque=false`，Original PNG 直接 RGBA 分带（C19-R02）。
3. **冻结移交**：单张与批量接纳时一次性核对并冻结 C18 auto + C19 composition 附件，执行端不补查档库/活态定位，重编 plan_id 不符即拒绝（C19-R01/03）。
4. **存档版本**：schema v11 / engine 0.12.0 已进入 Core 与 archive 的 schema 白名单和 `accepts_document_schema`；冷开恢复由服务集成测试验证。
5. **可撤销步**：桌面控制器把排序/显隐/透明度/变换/模板确认各做成一次整栈补丁，纯色拒绝变换，过期回执按 generation 丢弃。

## 未做 / 边界（如实保留，不代签）

- 真离线 Release 主链（T12）与 A/B GUI 比较、冷开后再改值、导出按钮 AX：`blocked/untested`。桌面控制器与 Tauri 命令已就位，但未完成 production.js 全量 UI 集成与真机手势。
- 累计驻留 / `F+max(E,P)` 的完整小额度预算矩阵、同包围盒不同笔迹的暖块失效探针：`untested`。
- 产品路径默认素材 provider（档库 + 本机定位）与真实格式解码：仅内置角标与测试注入 provider 接通；真实素材导入 GUI 未在此 Change。
- 不代签 C23 性能收口与 C24 正式安装包放行。
