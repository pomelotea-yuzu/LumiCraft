# C15 · 实施摘要（按实证口径）

## 判据逐行状态

- **C15-01**：`pass`（有限）。`artifacts/c15-verification/probe/witness-a3/skin-coverage.png` 与 `witness-b/skin-coverage.png` 是两张本机授权样片的真实 Vision 候选叠加；眼、唇、眉与发际带为硬排除，脸、臂、腿有正见证。第二张原片为 RAW，服务不能直接解码，本机转成 JPEG 后走服务路径；裙装花纹与水面倒影仍有零散绿色斑，未达到「人物范围内邻近非皮肤零权重」的完整断言，作为已知缺口保留，不冒充全通过。
- **C15-02**：`pass`（自动化）。`crates/lumicraft-core/tests/c15_skin_pixels.rs::skin_effect_is_limited_and_stitches_across_blocks` 验证柔肤／肤色生效、保护区逐像素不变、跨块与整图逐通道一致；冷暖与减红由 `SkinParams` 独立字段和 `canonical` 分离。真实画布落点、移点、半径与两项独立滑杆的正式构建 GUI 尚未采集，见 T13。
- **C15-03**：`pass`（自动化 + 真机冒烟）。`crates/lumicraft-service/tests/c15_skin_refinement.rs::confirm_edit_undo_and_reopen_keep_exact_skin_slot` 覆盖确认、参数编辑、撤销与冷重开对象读回；`unsafe_spot_blocks_preview_but_slot_is_recoverable` 覆盖非法点拒绝与逐点删除后恢复。冷重开当前只断言档库对象存活，方案指针恢复仍待真 GUI。零参数人物几何可用已在 core 编译入口修复。
- **C15-04**：`pass`。同一像素测试覆盖保护单变改变 `imaging_id`／`plan_id` 而不变 `develop_key`；全中性槽不追加身份与像素。柔肤半径与 halo 固定在 S 尺度，区域执行只按 `SKIN_HALO` 反查前序块。整机性能仍由 C23 收口。
- **C15-05**：`pass`（接线）。接纳时按确切修订冻结皮肤附件，在办与终态重取仅消费票内 `SkinAttachment`；预览、比较、兼容单张与批导统一走 `RenderPlan::compile_with_skin`。A/B 仅保护不同的服务屏障定点用例未单独实跑，正式出片 PNG 逐通道对照待 T13。
- **T13 真机冒烟**：`artifacts/c15-verification/gui/gui.json` 9/9 通过，正式 Release 二进制走「局部→人物→检测→应用→肤质→识别皮肤→应用精修」，档库 `skin_mask` 1 行、方案 schema 7。`artifacts/c15-verification/gui/gui-skin.png` 是界面取证。真机未采集同修订 100% 帧与 PNG 逐通道对照。
- **交付门禁**：最终 `./scripts/check.sh` 以 `artifacts/c15-verification/check-final.log` 为准；未通过不归档。

## 关键落点

- core：`skin.rs` 定义确认对象、硬排除、S 笔迹、祛瑕点与算子；`plan.rs` 在 C08 后、曲线／LUT 前固定插入 `SkinRefinement`，并把消费内容签入两种身份；`neighborhood.rs` 在同一源块实现限域祛瑕→保纹理柔肤→肤色，供体按 C08 后小核心按需读取。
- service：`skin.rs` 用 Vision 人脸关键点 + 确认人物规范覆盖导出候选，C32 `Analysis` 工作位准入；档库 v6 新增 `skin_mask` 条件写；预览、比较、兼容单张与批导共用冻结附件。
- desktop：`production/skin.rs` 暴露检测、确认、编辑、停用与能力命令；`skin_controller.js` 与「肤质」工具管理候选、滑杆、点位与叠加标记，标记不进照片帧或成片。
- 版本：文档 schema 7、存档标签 `0.8.0`、档库 user_version 6；显影前缀与旧档语义不变。

## 已知缺口与边界

1. 第二张真人样片的服务路径使用本机由授权 CR3 转换的 JPEG；原 CR3 不在本构建的可解码入口内。
2. 真实候选在裙装花纹、水面倒影处的零散相似色尚未被连通域过滤完全排除；不能据此宣称 C15-01 的负见证全部通过。
3. 正式 Release 真 GUI 只走了检测／确认／应用主路径；同修订 100% 帧与 PNG 逐通道对照、A/B 仅保护不同的在办冻结屏障尚未取证，不签 C15-02／05 的实机像素部分。
4. 不代签 C23 整机性能、C24 同包放行。
