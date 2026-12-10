# C15 · 人像皮肤精修与祛瑕 · 交接（2026-12-10 · 已归档）

状态：**已归档**，T01–T14 全部完成。6 段本地提交均未 push，最新提交 `d6ed7fa`；全量门禁 `artifacts/c15-verification/check-single-export.log` = `all gates: ok`（含 123/123 node 测试）。本 Change 提案已双审通过，5 判据 C15-01～05 的核心项均有自动化 + 正式 Release 真机或本机授权样片证据。增量已并入 [portrait-skin-refinement](../../../specs/portrait-skin-refinement/spec.md)（+2 Requirement）、[analysis-results](../../../specs/analysis-results/spec.md)、[macos-image-pipeline](../../../specs/macos-image-pipeline/spec.md) 与 [export-workflow](../../../specs/export-workflow/spec.md)（+1 Requirement）。

## 交付摘要

- **皮肤候选**：Apple Vision 人脸关键点 + C14 确认人物规范覆盖导出有界皮肤候选，C32 `Analysis` 工作位准入；硬排除眼唇眉发及邻接带，红蓝色度下限抑制近中性衣料误检。候选只在确认后入档，档库 v6 加 `skin_mask` 条件事务。
- **成像算子**：`SkinRefinement` 在 C08 后、曲线/LUT 前固定插入；限域点祛瑕用「C08 后」不可变输入的小核心供体，保纹理柔肤用有效皮肤权重归一的双半径亮度，冷暖与减红独立。全部只作用于确认皮肤范围，保护区与范围外零贡献；参数与保护内容进入 `imaging_id`／`plan_id`，不改变 `develop_key`。
- **编辑闭环**：右栏「肤质」工具支持检测、候选加/擦、显式确认、确认后滑杆、祛瑕点落点/移动/改半径/删除/撤销、停用与逐点恢复；档库对象与手势事务分离，冷重开可重新解析。
- **出片冻结**：预览、比较、兼容单张与批导统一冻结 `SkinAttachment`；按确切修订接纳，在办执行与终态重取只认票内附件。单张链曾漏带皮肤附件，已修并回归。
- **证据口径**：同修订准确 Region 帧与独立解码冻结 PNG 逐通道零差由服务层按 FIX06 口径取证，不用截图代替像素对照。

## 证据索引（本机 `artifacts/`，不入库）

- 皮肤探针：`artifacts/c15-verification/probe/witness-a5/`、`witness-b3/`（收紧后叠加）；原始/中间见证 `witness-a3/`、`witness-b/`。第二张原片为授权 CR3，本机转 JPEG 后走服务路径。
- 真 GUI：`artifacts/c15-verification/gui/gui.json` 9/9 主路径，`gui-skin.png`；扩展导出对照尝试 `gui/t13/gui.json`。
- 自动化：`crates/lumicraft-core/tests/c15_skin_pixels.rs`（10/10）、`crates/lumicraft-service/tests/c15_skin_refinement.rs`（7 passed + 1 ignored 真人探针）、`crates/lumicraft-service/tests/c15_pixel_parity.rs`（1/1）。
- 门禁与构建：`artifacts/c15-verification/check-single-export.log`、`release-build-t13.log`。判据逐项见 [implementation/README.md](implementation/README.md)。

## 本轮修复的真实缺陷

1. C14 实例蒙版回投误用代理尺寸，导致人脸落在确认人物区外；改按蒙版自身尺寸回投。
2. schema 7 的 engine 标签未进 `imaging_engine()` 白名单，污染 `develop_key` 使确认皮肤后人物附件失效。
3. `input_footprint_for` 漏算 `SKIN_HALO`，读集上界偏小，环带内局部笔画会命中过期块。
4. `canonical_no_local` 漏装皮肤绑定，改精修参数不失效分块缓存键。
5. 兼容单张出片只绑定 person+LUT，`ExportTask` 无 `skin`，确认皮肤后单张出片静默丢效果。

## 归档时如实保留的边界（不是 pass，不代签）

- 第二张样片草帽边缘仍有细窄暖色误检，未达「人物范围内邻近非皮肤零权重」完整断言；已挂账 [Q-016](../../../../docs/engineering/quality-backlog.md)（`待确认`）。干净排除需帽子/皮肤语义信息，超出 D1/D5 边界。
- 真 GUI 截图↔出片逐通道对照与 100% 画布点位/肤色手势未采集；同修订帧↔出片零差已由服务层口径取证，A/B 冻结屏障已取证。已挂账 [Q-017](../../../../docs/engineering/quality-backlog.md)（`待确认`，纯补验）。
- 第三项边界：第二张样片服务路径使用本机由授权 CR3 转换的 JPEG，原 CR3 不在本构建可解码入口内（Q-011 范围）。
- 不代签 C23 整机性能与 C24 同包放行；这些是各自范围，不另立 Q。

## 接手点

补验入口见 Q-016/Q-017；皮肤候选阈值集中在 `crates/lumicraft-service/src/skin.rs::derive_skin`；出片冻结链有单张（`export.rs`／`export_exec.rs`）与批导（`batch_export.rs`）两条，新增随票附件必须两处都接。
