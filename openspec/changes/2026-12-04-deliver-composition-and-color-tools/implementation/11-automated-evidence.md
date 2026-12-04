# 11 · 合并自动化证据（T11）

日期：2026-12-04。范围：C06-01…05 的自动化侧汇总；真 GUI 主路径与首次使用项不在此签收。

口径：`ignored` 在默认门禁里不算通过；受影响的条目用对应 `--ignored` 专项命令**实跑**并留日志。
未受本次改动影响的本机样片套件不重复采集；跨二进制的 1-LSB 差仍按 C05 结论，判据只在
**同一二进制上下文**内自比。

## 1. 按主题合并的证据

| 主题 | 结果 | 命令／用例（日志在 `artifacts/c06-verification/`） |
| --- | --- | --- |
| C06-01 构图几何、整数转框与拉水平 | pass | `cargo test -p lumicraft-core level_angle_cancels_tilt_and_ignores_direction`、`exec::tests::quarter_turn_reorders_pixels_without_resampling`；`node --test apps/desktop/src/geometry.test.js` |
| C06-02 曲线独立控制、非法点列拒绝、alpha 与扩展值 | pass | `cargo test -p lumicraft-core curve::tests`、`exec::tests::curves_run_after_point_ops_and_before_local_gain`；`node --test apps/desktop/src/curve_editor.test.js`；线上补丁 `cargo test -p lumicraft-desktop-proto curve_patches_map_the_channel_and_reset_to_null` |
| C06-03 八色域独立、过渡连续、近灰渐弱 | pass | `cargo test -p lumicraft-core mix::tests`；`node --test apps/desktop/src/color_mix_panel.test.js`；线上补丁 `cargo test -p lumicraft-desktop-proto mix_patches`；真 RAW 上的蓝色域对照见 `t11-raw-composition.log` |
| C06-04 同一确认快照走预览、100%、Fit 与 PNG 分带 | pass | `cargo test -p lumicraft-service --test composition_pixels`（6/6，`t11-composition-pixels.log`）、`fine_rotation_export_matches_preview_and_uses_rgba`；真 RAW 对照 `raw_composition_with_both_color_groups_shares_one_target`（`t11-raw-composition.log`） |
| C06-04 真 RAW 与两组颜色共用一轮 | pass | `cargo test -p lumicraft-service --test shared_targets -- --ignored`（2/2，`t11-shared-targets-raw.log`）：C05 原用例 + 新 C06-04 用例；新用例同批带构图＋曲线＋混色＋局部，一次 Full/Region/Fit/PNG 对照，checkpoint `sha256=34d33177dc6e6ca74411840c352cee9ad6496699493d10f50e29957bf49972c5 revision=1 plan=1fc51df1c5c0f52a stages=[raw.develop, working.curves, working.color_mix, working.local_gradient, compose.framing, compose.crop] crop=1078,1359,2871×3622 pixel0=[32,21,16,255]` |
| C06-04 预算拒绝与取消不遗留租约 | pass | `cargo test -p lumicraft-service --test exit_export_injection composition_and_both_colors_reject_and_cancel_without_leasing`：复用已有 `BudgetConfig`／`FaultPoint::BeforePublish` 注入点，构图＋曲线＋混色下帧/编码/导出槽位归零，文档与修订不动；同套件既有 4 条注入回归照常全绿 |
| C06-04 旧帧、旧映射与旧代次拒绝 | pass | `node --test apps/desktop/src/frame_gate.test.js`、`geometry.test.js`；`cargo test -p lumicraft-service preview_with_a_stale_composition_is_refused_before_it_renders`、`switching_source_invalidates_the_previous_geometry` |
| C06-05 单批提交、撤销、前后对比、重开续编 | pass | `cargo test -p lumicraft-service --test edit_session`、`--test observation`，`draft_cancel`/`commit` 账本回归；`c05_restart_roundtrip` 真样片腿见下表 |
| C06-05 合法旧档升读、坏档不覆盖 | pass | `c05_legacy_real` 与 `real_c04_legacy_pixel_equivalence_then_migrate`，见下表；T03 的 schema 组合与封档用例在默认门禁内 |
| 前端新增用例进门禁 | pass | `scripts/check.sh` 已纳入 `curve_editor.test.js` 与 `color_mix_panel.test.js`；本次门禁 Node 56/56 |

## 2. 受影响的 ignored 专项复跑（全部实跑，不以默认跳过充当通过）

| 套件／用例 | 结果 | 日志 |
| --- | --- | --- |
| `shared_targets` RAW 2 条（含新 C06-04 对照） | 2 pass | `t11-shared-targets-raw.log`、`t11-raw-composition.log` |
| `matrix_e2e::v16_raw_axis_changes_cache_key` | 1 pass | `t11-matrix-raw.log` |
| `c05_restart_roundtrip` 十四项往返 ×2 源 | 1 pass | `t11-restart-roundtrip.log` |
| `c05_restart_roundtrip` C04 旧档像素等价与迁移 | 1 pass | `t11-legacy-pixel.log`（普通图 9216 B、RAW 38440 B 含 alpha 逐字节一致） |
| `c05_legacy_real::real_c04_archive_opens_without_write_then_migrate` | 1 pass | `t11-legacy-real.log`（修订 6→7） |
| `point_ops_differential` 真普通图／真 RAW | 2 pass | `t11-point_ops_differential.log` |
| `work_cache_single_effect` 真普通图／真 RAW | 2 pass | `t11-work_cache_single_effect.log` |
| `texture_quantitative` 冻结夹具服务级／真图 | 2 pass | `t11-texture_quantitative.log` |
| `cold_delivery` 冷解码／小预算拒绝 | 2 pass | `t11-cold_delivery.log` |
| `warm_capacity` 三暖图容量回收 | 1 pass | `t11-warm_capacity.log` |

合计 **15 条 ignored 专项实跑通过**。另外 `composition_pixels` 6 条与新增注入用例 1 条不是 ignored，
已随默认门禁通过。

## 3. 新增的两条自动化用例

- `shared_targets::raw_composition_with_both_color_groups_shares_one_target`（ignored）：直接复用
  C05 的 RAW 路径、`workdir`/`capture`/`export_png`/`assert_*` 入口；曲线与混色在同一批补丁、
  同一计划、同一次采样，不为两组颜色另采一轮。核对 Full/Region/Fit/PNG、RGBA 颜色类型、
  计划步骤与源坐标渐变，并记录上表 checkpoint。
- `exit_export_injection::composition_and_both_colors_reject_and_cancel_without_leasing`（默认门禁）：
  复用 `BudgetConfig` 与 `FaultPoint::BeforePublish` 注入点，把构图＋两组颜色带入负例分支；
  失败后帧租约、编码租约与导出槽位都归零，不留成片或临时文件。

## 4. 未补跑与边界（如实）

- **io 层 21 条 ignored**（`raw_e2e` 9、`raw_reference_e2e` 6、`fixtures_e2e` 2、
  `pipeline_e2e` 1、`lumicraft-io --lib` 3）未重跑：C06 未改 io crate 与 RAW 后端，
  沿用 C05 的实测证据；不把它们写成通过，也不因未跑改判。
- **`pixel_parity` 的真样片腿与 `c05_restart_roundtrip` 的 GUI 存档根腿未跑**：前者要先退出 GUI
  应用、后者属于 T12 的真进程重启路径；留 T12，不以服务层结果代签。
- **B11／B12／L02 仍为 `untested`**：C05 交接明确未签收，本任务不因自动化证据改判。
- **真 GUI 的手感、色环观感、前后对比与重启续编留 T12**；本记录只覆盖自动化可达的判据。

## 5. 门禁

`./scripts/check.sh` 全绿：`cargo fmt --check`、`clippy -D warnings`、`cargo test --workspace`
（453 passed / 0 failed / 38 ignored，ignored 按上表与 C05 记录处理）、Node 56/56、洁净度。
日志：`t11-gate.log`。
