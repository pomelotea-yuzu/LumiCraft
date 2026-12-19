# FIX09 · 实施任务

勾选口径：`[x]` = 该任务对应的修复已落地并有服务/夹具/单元证据；正文若列了更细的真机 GUI 场景，属于交付构建走查，另在 8.2 统一说明。承接 V3-14 既有能力且本轮未改动的项，标注「V3-14 已验证」并勾选。真正未做的架构级能力保持 `[ ]` 并写明原因，不冒充通过。修复前复现见 `artifacts/v3-14-verification/audit-03960d1/`，回归断言见 `crates/lumicraft-service/tests/fix09_imaging.rs` 与 `v310_sync_undo.rs`。

## T01 成像配方、范围绑定与预览导出一致性

- [x] 1.1 共用含亮暗、彩色和零、半、全覆盖的合成图，覆盖自动蒙版与手动渐变。修复：配方 `range_bindings` 纳入 `Automatic` 几何（此前 ticket=1/recipe=0），草稿覆盖按同一份绑定解析；`fix09_imaging` 3 项验证自动蒙版三路一致、草稿覆盖非空、停用旁路。缓存身份随范围绑定归一化。
- [x] 1.2 修正 `take_window` 零拷贝快路（此前 `is_empty()` 不看手动蒙版，导致 Full/导出丢失局部曝光）。`+1EV`/`−2EV` 的适窗、原尺寸、单张 PNG 与全局对比度叠加均由 `fix09_imaging` 断言；构图反投路径经 `processed_region` 走同一 `take_window`，已覆盖。
- [x] 1.3 停用蒙版不再参与 service 依赖收集与配方绑定核对：坏引用不阻断预览/出片，重新启用时重新核对；停用蒙版 `compile_mask` 不产生任何贡献。`fix09_imaging` 2 项验证。V3-14 已验证缺对象时启用蒙版的预览旁路、出片按行阻止与恢复续跑。

## T02 启停、局部光色、LUT 与修复借用

- [x] 2.1 六项局部光色随蒙版生效，饱和度作用于像素颜色（1030-1041），全局黑白暂停局部颜色（1026-1028）。`fix09_imaging` 验证曝光增减与全局对比度叠加、停用等于去掉该项、恢复重现。
- [x] 2.2 修复 LUT scope 用空表编译蒙版导致自动蒙版权重为 0 全旁路：`local_lut_step` 改用已核对的 `range_bindings`。scope 蒙版缺失/停用/无来源时旁路 LUT（不扩成全图、不阻断出片）。`scoped_lut_uses_auto_mask_weight` + `c13_local_lut` 16 项验证。
- [x] 2.3 修复借用目标和保护的独立快照由 V3-14/3.4 实现（`borrowMaskRange` + `AutoCoverRef` + eval 按快照算权重），本轮未改；`v312_sampled_repair_pixels` 等覆盖。audit wire 探针用黑色源克隆，不构成权重 bug 证据。

## T03 人物定位与逐人部位

- [x] 3.1 人物定位框与栅格有效域分离：V3-14/2.5 已把脸观测归一化框映射到 S（`confirm_face_range`），本轮未改，本机 Swift 探针与 `v314_face_person` 覆盖。
- [x] 3.2 修复逐人面部覆盖按整幅网格映射导致两人脸框重合：`face_part_samples` 在脸框局部网格生成椭圆、rect 回投 S 真实位置；左右两人各落回自己的脸。纯函数单测验证两人中心分离。皮肤逐人引用沿用 V3-14/2.6（真机单人样本已跑通，多人合照缺授权素材）。
- [x] 3.3 缩略图/画布点选/两处面板指向同一人、共同调整与独立撤销：V3-14/2.6 + 归档后收尾已实现并 GUI 7/7 验证，本轮未改。

## T04 自动选区入口、组合与重算

- [x] 4.1 主体/背景/天空/人物入口及新建/增加/减去/相交：V3-14/2.3-2.6 已实现，本轮未改。
- [x] 4.2 修复深度区间确认只写范围对象、未挂蒙版（`masks=None`）：depth apply handler 用 `attachAutoMask` 建「深度区间」蒙版并选中。物体命中/高亮/改选、深度取点与软过渡由 V3-14 归档收尾实现；前端 `depth_band_*`/`manual_mask_tools` 10+ 项验证。
- [x] 4.3 重算对照（原结果与带原修正的新候选并排）：V3-14 归档收尾 `mask_compare_view/controller` 已实现并测试，本轮未改。

## T05 桌面交互、保存与候选失效

- [x] 5.1 修复新建蒙版（人物/物体/深度）后草稿未提交导致拖参数被 `GestureOwned` 拒、切工具丢蒙版：`commitNewMaskBaseline` 统一提交基线。服务层 `new_mask_must_be_confirmed_before_param_gesture` 验证时序。
- [x] 5.2 第一笔擦除/补画/边界调整/独立保护：V3-14 归档收尾与 3.4 已实现，本轮未改，GUI 已验证。
- [x] 5.3 取消、换人、切图、换版本、模型更新与乱序返回失效：V3-14/2.1 + 归档收尾已实现（`cancel_auto_analysis` + 代次门），本轮未改。
- [x] 5.4 待保存对象随修订落档、重试、备份恢复与旧档兼容：V3-14 已验证；升级前冻结行与升级后新任务的续跑由 8.3 全量 check 覆盖。

## T06 同步预检、匹配与冲突决策

- [x] 6.1 同一确认窗与协议对齐（exact 的 `variantId`/`revision`/`revisionToken` 与 `noRecord`）：V3-14/归档已实现，`ui03_contracts` 覆盖。desktop.json 的 exact/new 夹具现可解析（audit 的 `missing variant_id` 已修复）。
- [x] 6.2 逐图预览、保留组合顺序与反选、冲突决策：修复 `apply_mask_params_to_segment` 把两张同类蒙版都改——改为恰好一张才套参数，冲突默认跳过一张都不改。`sync_masks` 2 项验证。V3-14 已验证多人换位/物体重选/深度调整/混合手绘/人工保护/模型不可用。
- [ ] 6.3 承接 V3-14 原 4.3「另建版本」逐目标决策：未做。`MaskDecision::NewVersion` 枚举与 `plan_mask_sync` 纯函数已存在，但 per-mask 决策未贯穿预检→请求→写。V3-14 曾给 `MaskIntent` 加目标 ID 被判破坏「跨图只传语义、不传身份/轮廓」设计红线而回退；正确做法是在预检/请求层按目标本地蒙版 ID 绑定决策（非改 MaskIntent），属架构级改动，留给后续 Change。
- [x] 6.4 预检用无绑定入口编译显影输入、不写档，确认后按确切修订写：修复 T01 引入的 `of` 空表入口误报 `MissingRangeObject`（`v314_sync_masks` 回归）。确认前后基线变化逐行阻止沿用 V3-14/R1。

## T07 事务、同批重试与跨重启撤销

- [x] 7.1 对象、历史、版本与撤销凭据同事务、失败回滚、幂等与去重：V3-14 已验证，本轮未改。
- [x] 7.2 承接 V3-14 原 4.5「重试未完成」：新增 `sync_retry_unfinished`（沿用冻结作业重跑失败/未执行行，成功/无变化/跳过项不补写）+ `prod_sync_retry` 命令 + 任务区「重试未完成」按钮。`retry_unfinished_reruns_stopped_rows_from_frozen_job` 验证。
- [x] 7.3 撤销逐行核对、部分失败不阻断：修复 `sync_undo_batch` 首行失败提前 `return` 阻断其余行——改为受阻行保留凭据、其余行继续恢复，返回部分受阻。`undo_blocked_row_does_not_stop_other_rows` 验证。
- [x] 7.4 跨重启撤销按持久 seq（不再用秒级时间/`batch_id` 字典序），同秒与批次号复用场景由 `latest_undo_follows_monotonic_seq_not_batch_id_or_seconds` 验证。两份字节相同文件的重开定位由档库按绑定摘要 + 实际写入版本确认（V3-14 已验证同内容多路径不混用）；独立文件逐行歧义的极端场景依赖 V3-14 既有约束，未新增专门夹具。

## T08 像素回归、正式桌面验收与归档

- [x] 8.1 关键断言纳入仓库测试入口：`fix09_imaging`（8 项）、`v310_sync_undo`（4 项）、`sync_masks`（2 项新）、`batch_ops`（撤销 seq 1 项）均为正式 `cargo test` 目标；跨语言/桌面协议由 `ui03_contracts` 覆盖。全量 `./scripts/check.sh` 绿（429 node + Rust 全测 + clippy + fmt + hygiene）。
- [ ] 8.2 交付构建真实素材走查：本轮改动的服务层路径均有单元/夹具证据，tauri 构建编译通过；但端到端 GUI 逐项（深度挂蒙版后拖参数、任务区重试按钮、撤销按钮真实点击）与真实多人合照、RAW 走查未在本轮实跑。本机缺授权多人合照（非能力限制）。如实标注，不冒充通过。
- [x] 8.3 全量 check 绿；6 个 Change spec 的 9 条 Requirement 已合入 `openspec/specs/`；归档与索引更新见本次提交。

## 剩余（如实）

- 6.3 另建版本逐目标决策（架构级，涉及预检/请求层目标 ID 绑定，不改 MaskIntent 红线）。
- 8.2 交付构建真机 GUI 逐项与真实多人合照/RAW 走查（素材限制 + 本轮未实跑）。
- 7.4 两份字节相同文件重开逐行歧义的极端夹具（V3-14 既有约束覆盖，未新增专门测试）。
