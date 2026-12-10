# C15 · 实施摘要（按实证口径）

## 判据逐行状态

- **C15-01**：`pass`（有限）。`artifacts/c15-verification/probe/witness-a3/skin-coverage.png` 与 `witness-b/skin-coverage.png` 是两张本机授权样片的真实 Vision 候选叠加；眼、唇、眉与发际带为硬排除，脸、臂、腿有正见证。第二张原片为 RAW，服务不能直接解码，本机转成 JPEG 后走服务路径；初版在裙装花纹与水面倒影有零散绿色斑；追加红蓝色度下限（`chroma_floor`，按种子色度成比例并设绝对底）后，主样片的衣料／倒影误检基本清除，第二张的裙装斑明显缩小。`witness-a5`、`witness-b3` 是收紧后的叠加：脸、臂、腿为正见证，眼唇眉发为硬排除。第二张草帽边缘仍有细窄绿色（草编暖色度接近皮肤），未达到「人物范围内邻近非皮肤零权重」的完整断言，按已知缺口保留，不冒充全通过。
- **C15-02**：`pass`（自动化 + 服务层逐通道对照）。`crates/lumicraft-core/tests/c15_skin_pixels.rs` 10 项：`skin_effect_is_limited_and_stitches_across_blocks` 验证柔肤／肤色生效、保护区逐像素不变、跨块与整图逐通道一致；`cool_warm_and_reduce_red_act_independently` 验证两轴独立；`skin_spot_rejects_bad_donor_but_accepts_valid_one` 与 `budget_rejection_fails_before_any_pixel_is_written` 验证坏供体与分配前拒绝；`skin_stage_sits_after_c08_and_before_curves` 锁定算子顺序；冷暖与减红由 `SkinParams` 独立字段和 `canonical` 分离。`crates/lumicraft-service/tests/c15_pixel_parity.rs::skin_region_frame_matches_frozen_png_at_same_revision` 按 FIX06 口径证明同修订准确 Region 帧与独立解码的冻结出片 PNG 逐通道零差，停用皮肤后像素改变。真实画布落点、移点、半径与两项独立滑杆的正式构建 GUI 尚未采集，见 T13。
- **C15-03**：`pass`（自动化 + 真机冒烟）。`crates/lumicraft-service/tests/c15_skin_refinement.rs::confirm_edit_undo_and_reopen_keep_exact_skin_slot` 覆盖确认、参数编辑、撤销与冷重开对象读回；`unsafe_spot_blocks_preview_but_slot_is_recoverable` 覆盖非法点拒绝与逐点删除后恢复；`switching_before_confirm_invalidates_skin_candidate`、`missing_skin_dependency_blocks_preview_and_recovery_restores_it`、`old_spot_outside_new_skin_range_is_reported_and_recoverable` 覆盖提交前切换、依赖停用／恢复与保护带旧点恢复。冷重开当前只断言档库对象存活，方案指针恢复仍待真 GUI。零参数人物几何可用已在 core 编译入口修复。
- **C15-04**：`pass`。同一像素测试覆盖保护单变改变 `imaging_id`／`plan_id` 而不变 `develop_key`；全中性槽不追加身份与像素。柔肤半径与 halo 固定在 S 尺度，区域执行只按 `SKIN_HALO` 反查前序块。`cold_tile_read_set_upper_bound_includes_skin_halo` 与 `skin_binding_changes_invalidate_tiled_block_cache_key` 锁定两处修复：`input_footprint_for` 此前漏算 `SKIN_HALO`（读集上界偏小、环带内局部笔画会命中过期块），`canonical_no_local` 此前漏装皮肤绑定（改精修参数不失效分块缓存键）。整机性能仍由 C23 收口。
- **C15-05**：`pass`（接线 + 服务层逐通道对照）。接纳时按确切修订冻结皮肤附件，在办与终态重取仅消费票内 `SkinAttachment`；预览、比较、兼容单张与批导统一走 `RenderPlan::compile_with_skin`。`batch_freezes_skin_protection_a_after_switching_to_b_with_same_params` 实跑同参数不同保护的在办冻结与终态重取，命中 A 的绑定身份而非活态 B；新增两个仅测试取证助手读回在办／终态票的皮肤绑定身份。单张出片曾漏带皮肤附件（真 bug），已修：`ExportTask` 增 `skin` 字段，`submit_export` 解析并冻结、`export_inner` 消费、`ExportGate::bind_skin` 按票绑定；`single_export_freezes_skin_attachment` 锁定。服务层逐通道对照见 C15-02。
- **T13 真机冒烟**：`artifacts/c15-verification/gui/gui.json` 9/9 通过，正式 Release 二进制走「局部→人物→检测→应用→肤质→识别皮肤→应用精修」，档库 `skin_mask` 1 行、方案 schema 7。`artifacts/c15-verification/gui/gui-skin.png` 是界面取证。追加的 `artifacts/c15-verification/gui/t13/gui.json` 尝试皮肤确认前后各导出一张原尺寸 PNG 并独立读回逐通道对照；NSOpenPanel 目标目录选择未落到预期目录，两次读回均 `missing`。同修订帧↔出片逐像素对照已由服务层用例（非截图口径）补齐，见 C15-02；真 GUI 截图↔出片对照按缺口保留。
- **交付门禁**：最终 `./scripts/check.sh` 以 `artifacts/c15-verification/check-single-export.log` 为准，`all gates: ok`。已归档，保留边界见 [HANDOFF.md](../HANDOFF.md) 与台账 Q-016／Q-017。

## 关键落点

- core：`skin.rs` 定义确认对象、硬排除、S 笔迹、祛瑕点与算子；`plan.rs` 在 C08 后、曲线／LUT 前固定插入 `SkinRefinement`，并把消费内容签入两种身份；`neighborhood.rs` 在同一源块实现限域祛瑕→保纹理柔肤→肤色，供体按 C08 后小核心按需读取。
- service：`skin.rs` 用 Vision 人脸关键点 + 确认人物规范覆盖导出候选，C32 `Analysis` 工作位准入；档库 v6 新增 `skin_mask` 条件写；预览、比较、兼容单张与批导共用冻结附件。
- desktop：`production/skin.rs` 暴露检测、确认、编辑、停用与能力命令；`skin_controller.js` 与「肤质」工具管理候选、滑杆、点位与叠加标记，标记不进照片帧或成片。
- 版本：文档 schema 7、存档标签 `0.8.0`、档库 user_version 6；显影前缀与旧档语义不变。

## 已知缺口与边界

1. 第二张真人样片的服务路径使用本机由授权 CR3 转换的 JPEG；原 CR3 不在本构建的可解码入口内。
2. 红蓝色度下限清除了主样片衣料／倒影误检，但第二张草帽边缘仍有细窄暖色误检；不能据此宣称 C15-01 的负见证全部通过。
3. 正式 Release 真 GUI 走通检测／确认／应用主路径；A/B 冻结屏障与同修订帧↔出片逐通道对照已由服务用例（FIX06 口径）取证。真 GUI 截图↔出片、皮肤前／后成片读回未取到，不签 C15-02／05 的真 GUI 像素部分。
4. 不代签 C23 整机性能、C24 同包放行。
