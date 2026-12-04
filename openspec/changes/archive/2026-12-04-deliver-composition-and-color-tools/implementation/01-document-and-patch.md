# 01 · 编辑数据与补丁（T01）

日期：2026-12-04。范围：D3／C06-05 的数据与提交入口部分。不包含源边界计算（T02）、
存档版本组合与读库迁移（T03）、快照／计划接线（T06）与任何界面（T07–T10）。

## 做了什么

- `lumicraft-core`：`EditDocument` 升到 **schema 2**，新增三组结构化数据——
  `Framing{quarter_turns, angle_tenths}`、`Curves{rgb,red,green,blue}`（2–16 点、0…4096 刻度、
  端点 x 固定、内部严格递增）、`ColorMix`（八固定色域，色相 ±30°、饱和／明度 ±100）。
- 同一处集中校验：构图角、裁框、渐变、曲线、色域与全局参数都走 `EditDocument::validate`；
  批补丁在 `EditLedger::apply_batch` 里"整批校验后一次落地"。
- 中性归一化：4 次四分之一转→0 次、整幅 G 裁框→`None`、单位曲线→不设置、
  写回默认值的全局参数→缺席；色域零值与中性色域不进身份。
- 身份：`canonical_parts()` 增加三组字段，`canonical_framing/curves/color_mix` 与
  `canonical_crop/gradient` 同一处实现（`plan.rs`），文档与快照共用。
- `lumicraft-service`：`EditPatch` 增加 `Framing`、`Curve{channel,curve}`、
  `ColorBand{band,adjust}`、`ColorMix`；`Crop` 补丁值域改为构图网格 G，
  形状校验与边界校验分开。`Observation::Before` 保留确认构图（原来会把旋转抹成零）。
- 存档测试补一条 v2 三组字段的逐字段往返（`gradient_and_crop_survive_the_round_trip_bit_for_bit`）。

## 证据（判据 → 结果 → 命令）

| 判据 | 结果 | 命令／用例 |
| --- | --- | --- |
| 默认文档在中性、可序列化往返、身份稳定 | pass | `cargo test -p lumicraft-core document::tests::default_document_is_neutral_in_every_slice` |
| 构图角范围、等价转数归一、零细转的 G 尺寸与 90° 宽高互换 | pass | `cargo test -p lumicraft-core framing_`、`cargo test -p lumicraft-core crop_is_checked_against_the_quarter_turned_grid_and_needs_a_frame_when_angled` |
| 曲线点数／刻度／端点／单调与通道归属 | pass | `cargo test -p lumicraft-core curve_points_are_ticks_with_fixed_endpoints_and_strict_order` |
| 色域三轴范围、中心角、单域与整组重置互不牵连 | pass | `cargo test -p lumicraft-core color_mix_axes_are_bounded_and_neutral_only_at_zero`、`cargo test -p lumicraft-service curves_and_color_bands_only_touch_their_own_slice` |
| 同批拒绝：角度与裁框同批生效，非法批不留半个字段 | pass | `cargo test -p lumicraft-service gesture::tests::framing_and_crop_land_in_the_same_batch_and_atomically`、`gesture::tests::invalid_new_patches_are_refused_without_leaving_a_draft` |
| 等价写法不产生新修订（4 转、整幅裁框、单位曲线） | pass | `cargo test -p lumicraft-service gesture::tests::equivalent_composition_forms_do_not_create_revisions` |
| v2 文档经存档逐字段往返 | pass | `cargo test -p lumicraft-service archive::tests::gradient_and_crop_survive_the_round_trip_bit_for_bit` |
| 门禁 | pass | `./scripts/check.sh`（fmt／clippy -D warnings／全 workspace 测试／Node 37 条／洁净度） |

## 边界与已知缺口（如实）

- **几何只到"零细转"**：`Framing::grid_extent` 只给四分之一转后的整数网格，裁框边界按它判；
  非零细转的 G 尺寸、内接裁框求解、正逆映射与源范围复核全部留给 T02。当前对非零细转只查
  裁框形状，不查它是否落在旋转后的有效四边形内。**（T02 已补齐：见
  [02-composition-geometry.md](02-composition-geometry.md)，此缺口关闭。）**
- **v1 档读回尚未接入**：`DOCUMENT_SCHEMA_VERSION = 2` 已生效，schema 1 记录会被
  `DocumentError::UnsupportedSchema(1)` 拒绝并在查档处封档。这正是 T03 的范围
  （v1/v2 版本组合、先校验后迁移、封档持续、旧档测试扩展），本任务按要求不做读库迁移。
  **（T03 已补齐：见 [03-archive-versions.md](03-archive-versions.md)，此缺口关闭。）**
- **engine 仍是 0.2.0**：v2 文档目前带 0.2.0 标签。0.3.0 与"schema ↔ engine"组合表随 T03
  的版本校验一起落，避免在组合表出现之前先写一组没有规则约束的标签。
  因此 `cargo test -- --ignored` 里 `c05_legacy_real`、`c05_restart_roundtrip` 的
  "迁移后 0.2.0" 断言需要在 T03 一并更新。**（T03 已落：engine 0.3.0、组合表与断言更新，
  见 [03-archive-versions.md](03-archive-versions.md)。）**
- **C05 的 `legacy_archive_opens_without_write_and_migrates_on_next_commit` 现在写的是
  schema 2 记录**（用的是当前常量），它证明的是"打开不写库、下一次确认落新标签"这条路径，
  不再证明真实 v1 档的读回；真实旧档用例由 T03 重建。
- **快照尚未携带新字段**：`ImagingSnapshot`／`RenderPlan` 仍只描述 crop／gradient，
  曲线／颜色混合／构图角不影响 `imaging_id`，预览与导出在 T06 之前看不见这些编辑。
  这与"界面未接入"一致（T09/T10 才可能产生这类编辑），但**不能**当作 C06-02…C06-04 已通过。
