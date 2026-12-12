# C21 · 实施结论（本机）

## 构建身份与启动

- 源码基线：commit `57c7f58`（T01–T13 全部本地提交，未 push）。
- 候选 `.app`：`artifacts/c21-verification/release/build-target/aarch64-apple-darwin/release/bundle/macos/LumiCraft.app`（74.52 MiB）。
  - 二进制 SHA-256：`bb7f68c449097a79fcb80d646ac46edc6a9ff2ab4a3c1f936981b3ca5a3b5b6a`
  - 深度模型权重 SHA-256：`fa60d9b6a155734f…`（48 MiB，随包声明见 `tauri.conf.json` resources）
  - 构建命令：`cd apps/desktop && CARGO_TARGET_DIR=../../artifacts/c21-verification/release/build-target npm run tauri -- build --bundles app --target aarch64-apple-darwin --ci -- --locked`
  - 未签名公证、未发布；仅供本 Change 离线取证，不是公开安装包。
- 启动：`LUMICRAFT_AUTOOPEN=<普通图> <app>/Contents/MacOS/lumicraft-desktop-proto`。
- 构建身份登记：`artifacts/c21-verification/release/build-identity.json`。

T01 准入探针、A/B 预登记见证、T12 Release 证据保留于 `artifacts/c21-verification/`（本机，不入库）。下列子证据通过不代表完整场景通过。

## 判据 → 结果 → 证据

| 判据 | 结果 | 命令 / 证据 |
| --- | --- | --- |
| C21-01 深度来源/对准/焦点确认 | 服务与 Release 样本 `pass`；真 GUI 点焦 `pass`（`c07ad80` 修复包） | T01 许可（Depth-Anything-V2-Small Apache-2.0）与工作集登记 `artifacts/c21-verification/probe/T01-conclusion.md`；包内真实模型 A 三层 0.359>0.017>0.004、B 发丝 0.196>0.000（`c21_depth_provider.rs::real_depth_on_registered_samples`，用包内 mlmodelc）；确认事务/撤销/冷恢复 `c21_lens_confirm.rs`（6 项）。GUI 控件装配与 5 项 JS 单测在门禁内。 |
| C21-02 版本/坏档/旁路/原子 | `pass` | `c21_lens_archive.rs` 4 项（v13 往返、坏段拒绝、对象原子落、schema 白名单）；`c21_lens_confirm.rs` 强度/启停草稿、replace、归零旁路。抓到并修 `canonical_parts` 漏 lens_blur 致设置被判同值的真 bug。 |
| C21-03 跨块目标/边缘/复用 | 目标对照与分带重拼 `pass`；块级缓存复用计数 `untested` | `c21_lens_exec.rs` 6 项：虚化生效/焦内保纹理/离焦模糊、身份含焦点/强度/内容、零强度旁路、分带重拼整帧逐位零差、Region 与整帧对应区零差、两档预算同输出。`lens_blur.rs` 11 项算子/深度查询单测。块级 halo 正反复用计数与完整非对称夹具未逐项取证。 |
| C21-04 出票冻结与重取 | `pass` | `c21_lens_confirm.rs::confirmed_depth_exports…`：确认深度出片与基线有区分像素、冷开重出逐通道零差；`submit_export` 与 batch accept 冻结 lens 附件、终态重试从原票快照重取、执行端重核 plan_id。抓到并修两处真 bug（分带出片绕过 lens、单票 lens 附件未绑到在办票）。 |

## 门禁

`./scripts/check.sh` 全绿（cargo fmt / clippy -D warnings / cargo test / 洁净度 / 200 node tests）。C21 定向：core lens 12 + 执行 6、service 存档 4 + 确认 7（含铺边焦深）+ 冷开预览 1 + 供应者 3 + 额度 2、JS 5（含提示显隐与角标重读）。全 workspace clippy 严格档干净。修复包 `c07ad80` 重新构建通过、包内资源核对完成（`331fb63e…`）。

## 整链发现并修复的真 bug

1. **`canonical_parts` 漏 lens_blur**（T04）：EditDocument 内容身份不含虚化段，强度/启停变化全被 commit 判为 Unchanged。补入后设置链才推进修订。
2. **`DepthObjectRef.source_width/height` 语义错位**（T04）：确认时填了 S 尺寸，而 rect 是深度栅格坐标，validate 拒绝。统一为模型输出分辨率（518×392）。
3. **快照层漏 lens_blur 字段**（T05 前置）：ImagingSnapshot 与 `snapshot_with_document` 未带段，执行接线推不动。补齐所有快照字面量（不进显影键）。
4. **分带出片绕过 lens**（T10）：出片走 `execute_full_band_with`，而 lens 分派只在 `execute_plan_with_stages`。补整图回退分派，修复"出片不带虚化"。
5. **单票 lens 附件未绑定在办票**（T10）：接纳端 resolve 了 lens，但 gate 内存 task 的 lens 仍为 None，执行端重编 plan_id 不一致报 `Stale(plan)`。补 `gate.bind_lens`。
6. **深度模型未随包**（T12 前提）：`tauri.conf.json` resources 只有 SkySegSmall，桥接按 DepthSmall 找资源会失败。补声明。
7. **预览票只挂内部绑定**（真 GUI 冷开）：`bind_auto/bind_lens` 只改 gate 内部副本，返回执行端的票缺 lens，重编计划不同报 `service.stale.plan`，冷开画布黑屏。补 `PreviewGate::bound_task` 并在两条请求路径返回绑定后的票；`c21_lens_preview` 回归。
8. **冷开/撤销后镜头面板不刷新**：复选框谎报未启用，拖强度会把 enabled 静默改 false。打开/撤销/重做三处补 `lensController.refresh()`。
9. **确认回执缺文档**：`prod_lens_confirm` 只回 object_id/revision/focus_depth，前端 `applyRevision` 把 `state.doc` 置空——保存角标停在旧修订、状态行谎报「首次编辑」。改为与 `prod_lens_set` 同款回执；确认/设置后清提示并重读保存角标。
10. **铺边深度按整格归一化**：焦点采样与执行侧深度场都乘整格 518×392，竖图两侧落在中灰铺边（无效→不虚化、不可点焦），中央内容整体错位。两处改按 rect 带内坐标；`sample_focus_depth` 与核心 `lens_grid_coord` 补回归。
11. **散景热循环堆分配与重复三角函数**：每像素 17 次 `Vec` 新建（24MP≈4.1 亿次）与 8 亿次 sin/cos；改定长数组与每帧单位盘方向，A 24MP 出片由 >12 分钟降到约 6 分钟。属性能观察，正式收口交 C23。

这些说明纯单测/门禁不足以覆盖新 schema 与多执行入口的接线，服务级整链与 Release 包核对是必要补充。

## 边界（不冒充通过）

- **真 GUI 点焦主链已 `pass`（`c07ad80` 修复包，2026-12-12）**：估计→未应用态改点中/远/近→应用焦点（r1）→冷开（画布出图、面板复原、角标 r1）→改强度 82（r2）→当前 1 张 PNG 原尺寸出片；独立读回焦点窗纹理保留 97.4%、中/远降至 27.6%/62.7%，全图 32.9% 有区分像素，见本机 `artifacts/c21-verification/release/gui_main_chain.json` 与 `gui-run-final4/`。主链抓出并修复预览票缺绑定、冷开面板不刷新、确认回执缺文档、铺边深度整格归一化、散景热循环五处缺陷（第 7–11 条）。全尺寸散景本机约 6 分钟属性能观察，并行/加速评估交 C23；B 图发丝边缘仍以包内真实模型服务证据为准，RAW/所选/整组 GUI 出片未取证据。
- **C21-03 完整非对称夹具与块级 halo 复用 `untested`**：分档/实际前缀正反复用计数、C19 照片层错位缩放 + 独立背景 + 整幅辉光的组合矩阵未逐项取证；分带虚化走整图回退（语义正确、未做 halo 块复用优化）。不据此放宽判据。
- **性能/预算**：`max_external_bytes` 由 64MiB 提到 256MiB（用户授权，T01 实测框架加载增量约 187MiB）；预算相关 c08/c32/br02 回归全过。真实复合负载与整机并发不代签 C23。
- **C24 正式安装包放行**：不代签。首版功能与架构完整性由 C24 统一核验。
