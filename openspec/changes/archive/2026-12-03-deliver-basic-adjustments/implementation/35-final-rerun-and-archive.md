# 35 · T35 最终构建复跑与归档

日期：2026-12-04。状态：**T35 完成**。最终门禁全绿；T01 前置表 ignored 全量复跑通过；
增量规范并入三份主 specs；change 移入 `openspec/changes/archive/`。

## 1. ignored 全量复跑（绑定当前构建）

| 套件 | 结果 |
| --- | --- |
| `lumicraft-io --lib --ignored` | 3 过 |
| `raw_e2e`（`--test-threads=1`） | 9 过 |
| `raw_reference_e2e` | 6 过 |
| `fixtures_e2e` | 2 过 |
| `pipeline_e2e`（真样片闭环） | 1 过 |
| `lumicraft-service --test matrix_e2e --ignored` | 1 过 |
| `lumicraft-core --test c05_reference` | 7 过 |
| `shared_targets` / `point_ops_differential` / `texture_quantitative` / `work_cache_single_effect` / `warm_capacity` / `cold_delivery` / `pixel_parity`（真样片腿） | 各自全过 |
| `c05_legacy_real`（真实 C04 旧档迁移） | 1 过 |
| `c05_restart_roundtrip`（十四项往返 ×2 腿＋GUI 存档根写入） | 全过（`C05_ORDINARY` 与旧档腿须分别指向各自登记源，不可共用） |

定点复核：`param::tests::ordinary_admits_color_offsets_but_raw_axis_entry_stays_separate`（V08 面）、
`archive::tests::legacy_group_accepts_old_keys_and_refuses_new_key_or_ordinary_wb`（B09 面）通过。
`./scripts/check.sh` 全绿（fmt／clippy -D warnings／cargo test／Node 37 条／hygiene）。

## 2. B01–B12 工程证据状态

- 全过：B01–B05、B07–B10（服务层自动化＋既有真 GUI 取证，见各 implementation 文件）。
- **untested**：B11（T33，GUI 探针协议被砍）、B12/L02（T34，需真实操作者）——C12 发布前必须补。
- B06/B09 的普通图正例/旧 WB 拒绝由上述具名测试与 T27/T31 覆盖，未相互替代。

## 3. 归档动作

- `specs/{basic-adjustments, macos-image-pipeline, nondestructive-workspace}` 并入
  `openspec/specs/`（basic-adjustments 为新能力规范，含证据状态注记；另两份替换被修改的 Requirement）。
- change 目录移入 `openspec/changes/archive/2026-12-03-deliver-basic-adjustments/`，
  HANDOFF.md 改为归档交接；`openspec/specs/README.md` 与 `AGENTS.md` 索引更新。
