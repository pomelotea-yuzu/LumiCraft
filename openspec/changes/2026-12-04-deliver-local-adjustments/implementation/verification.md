# C07 · 合并自动化证据（T11）

日期：2026-12-05。范围：C07-01…05 中归自动化的判据；真 GUI 主路径（T12）不在此签收。

口径沿用 C06：`ignored` 在默认门禁里不算通过，受影响的条目用对应 `--ignored` 专项命令
**实跑**并留日志（`artifacts/c07-verification/`）；跨二进制 1-LSB 浮点差仍按 C05 结论，
像素等价只在**同一二进制上下文**内自比。日志里的环境变量：

- `C05_ORDINARY`＝`datasets/proto-photos/_DSC3073.JPG`、`C05_RAW`＝`datasets/raw-samples/_DSC3073.NEF`（十四项往返）
- 旧档等价腿用 `artifacts/c05-fixtures/c05_alpha_canonical_o6.png` + 同 RAW + C04 基线库
- 注意：计划里的渐变端点按 RAW 竖幅书写，测试在开图后按**有效源尺寸等比钳进图内**（方向与过渡比例不变），写档、断言与独立参考共用这份几何。

## 1. 按验收主题合并的证据（默认门禁内）

| 主题 | 结果 | 命令／用例 |
| --- | --- | --- |
| C07-01 选区独立编辑、白名单与上限 | pass | `cargo test -p lumicraft-service --lib gesture::tests::local_patches_are_located_by_id_and_whitelist_their_params`、`ninth_local_region_is_refused_as_a_whole`、`toggling_and_overwriting_the_same_values_produce_no_revision`（停用/启用/同值/删除/撤销整区恢复） |
| C07-01/03 切换与覆盖不产生修订 | pass | 同上 `toggling…`：修订号与渲染代次断言；`edit_session` 撤销回归照常全绿 |
| C07-02 线性/径向权重与退化拒绝 | pass | `cargo test -p lumicraft-core --lib local::tests`（linear 投影截断、径向羽化/硬边、端点太近与越界拒绝）；`exec::tests::crop_does_not_move_the_gradient_field`、`gradient_still_follows_source_coordinates_after_rotation`（旋转与裁剪不挪权重场） |
| C07-03 画笔连通、断笔、加擦与限长 | pass | `local::tests::brush_*`（单点圆、羽化、子路径不误连、加擦顺序）；`gesture::tests::brush_limits_are_enforced_by_the_ledger_not_truncated`（512 点边界可接纳、超限整批拒绝不落地） |
| C07-04 同快照像素对照（合成图） | pass | `cargo test -p lumicraft-service --test composition_pixels radial_and_brush_regions_match_full_output_and_bypass_when_disabled`：径向＋画笔（含出界足迹与擦除）＋禁用区同批，全尺寸 PNG 与两块 100% 裁片（跨接缝）逐通道一致；全部停用后与无局部快照**同成像身份**（零效果旁路）；禁用区不进身份 |
| C07-04 交错失败（迟到确认） | pass | `gesture::tests::context_invalidation_rejects_late_apply_and_gives_controlled_commit`：失效后 apply 被拒、commit 受控回执、新手势可提交；`invalidate_context` 把被作废意图登记为已结算 |
| C07-04 预算拒绝与取消不留租约 | pass | `cargo test -p lumicraft-service --test exit_export_injection local_regions_reject_and_cancel_without_leasing`：径向＋出界画笔与构图同批，帧租约归零、导出槽位与 IPC 租约归还、取消不留成片 |
| C07-05 旧档像素等价（同二进制） | pass | `exec::tests::migrated_single_gradient_matches_the_independent_legacy_reference`（迁移选区 vs 独立旧公式逐位）；真样片腿 `real_c04_legacy_pixel_equivalence_then_migrate`（普通图与 RAW 的 100% 区域与 C04 基线**逐字节一致**） |
| C07-05 重开续编与草稿不落档 | pass | `edit_session::tests::local_regions_survive_reopen_with_breaks_and_continue_editing`：三类选区逐字节恢复、断笔子路径保留、续编恰好推进一版、未确认手势不持久化 |
| C07-05 版本组合与坏档 | pass | `archive::tests::previous_schema_migrates_on_read_and_version_mixes_are_refused`（v1+0.2.0 可读、混搭拒绝、行/JSON schema 不一致封档）；core `previous_documents_migrate_the_single_gradient_into_one_enabled_region`（零 EV 保留几何、v2 拒混入新字段） |
| 线上协议 | pass | `cargo test -p lumicraft-desktop-proto --lib local_patches_*`（四类补丁解析、几何透传含断笔与出界点、缺字段/未知几何/非数值拒绝） |
| 前端纯函数进门禁 | pass | `scripts/check.sh` 已纳入 `local_tools.test.js`（ID 只增不减、径向钳制、手柄、断笔点数、源内判定）；Node 66/66 |

## 2. 受影响的 ignored 专项复跑（全部实跑）

| 套件／用例 | 结果 | 日志 |
| --- | --- | --- |
| `shared_targets` RAW 2 条 | 2 pass | `t11-shared-targets-raw.log` |
| `matrix_e2e::v16_raw_axis_changes_cache_key` | 1 pass | `t11-matrix-raw.log` |
| `c05_restart_roundtrip` 十四项往返（普通图＋RAW） | 1 pass | `t11-restart-roundtrip.log` |
| `c05_restart_roundtrip` C04 旧档像素等价与迁移 | 1 pass | `t11-legacy-pixel.log`（普通图 9216 B、RAW 38400 B 区域逐字节一致；标签 0.4.0/schema 3） |
| `c05_legacy_real::real_c04_archive_opens_without_write_then_migrates` | 1 pass | `t11-legacy-real.log`（修订 6→7） |
| `point_ops_differential` 真普通图／真 RAW | 2 pass | `t11-point_ops_differential.log` |
| `work_cache_single_effect` 真普通图／真 RAW | 2 pass | `t11-work_cache_single_effect.log` |
| `texture_quantitative` 冻结夹具服务级／真图 | 2 pass | `t11-texture_quantitative.log` |
| `cold_delivery` 冷解码／小预算拒绝 | 2 pass | `t11-cold_delivery.log` |
| `warm_capacity` 三暖图容量回收 | 1 pass | `t11-warm_capacity.log` |

合计 **15 条 ignored 专项实跑通过**。`composition_pixels` 新增 1 条、`exit_export_injection` 新增 1 条
非 ignored，已随默认门禁通过。

## 3. 本轮新增的自动化用例

- `composition_pixels::radial_and_brush_regions_match_full_output_and_bypass_when_disabled`（默认门禁）：
  径向＋画笔（出界足迹、擦除笔画）＋禁用线性同批；PNG↔100% 跨接缝逐通道一致；零效果旁路。
- `exit_export_injection::local_regions_reject_and_cancel_without_leasing`（默认门禁）：局部进负例分支。
- `edit_session::local_regions_survive_reopen_with_breaks_and_continue_editing`（默认门禁）：三类选区存档往返。
- `gesture` 5 条（补丁定位/白名单/上限/同值不修订/上下文失效）、`local` 5 条、`plan` 1 条、`exec` 1 条、桌面 3 条、Node 6 条。

## 4. 未补跑与边界（如实）

- **io 层 21 条 ignored** 未重跑：C07 未改 io crate 与 RAW 后端（仅 `decode.rs` 快照字段改名），沿用 C05/C06 证据。
- **C07-04 的真 RAW 局部同快照对照**：`shared_targets::raw_composition_with_both_color_groups_shares_one_target`
  本轮仍带局部线性（checkpoint 里的 `working.local_adjustments`）实跑通过；画笔在真 RAW 上的专项未另采，
  留 T12 的真实画布路径覆盖。
- **C07-01 的真实画布交互、覆盖层观感、前后对比**：归 T12；本记录只覆盖自动化可达判据。
- C05 的 B11／B12／L02 仍为 untested，不改判。
