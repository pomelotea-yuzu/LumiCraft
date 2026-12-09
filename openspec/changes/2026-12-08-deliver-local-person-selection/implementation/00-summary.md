# C14 · 实施摘要（2026-12-09）

T01–T13 已完成；T14–T15 真包与真 GUI 仍待做，不因自动化全绿代签。以下只记判据、结果与证据落点。

| 判据 | 结果 | 命令或证据 |
| --- | --- | --- |
| C14-01／02／03 合成反例与坐标 | pass | `cargo test -p lumicraft-service --test c14_person_selection`：10 passed / 1 ignored；文件内 `single_person_scope_rejects_none_multiple_and_invalid`、`budget_refusal_frees_in_flight_and_same_key_can_retry`、`confirmation_transaction_failure_keeps_previous_head_and_retry_works`、`person_edits_replace_resets_strokes_and_undo_redo_follow_revisions`、`presets_and_sync_never_carry_person_region`、`bad_person_object_opens_variant_but_blocks_accurate_frame` |
| C14-01 真人 Vision 准入 | pass（探针，不等同 T15） | `artifacts/c14-verification/sample-registry.md`；`real_vision_single_person_probe` 1 passed / 1 ignored，provider `vision.instance.rev1/os/Version 27.2.1 (Build 26B131).revision1` |
| C14-04 配方顺序与局部像素 | pass | `cargo test -p lumicraft-core --test c14_person_pixels`：2 passed；独立参考核对 LUT 先于人物局部、覆盖内外、反序可辨与附件身份错配拒绝 |
| C14-04 单张／批项双冻结 | pass | `compatible_single_and_batch_freeze_person_and_lut_together`、`batch_rejects_item_with_missing_person_object_but_keeps_valid_item`；覆盖兼容单张、非当前批项、接纳后换人不改票、坏项隔离 |
| C14-05 母版来源 | pass（包验未做） | `artifacts/c14-verification/icon-provenance.md`；正式 `icon.png` 摘要 `b1385d84…`，构建脚本改为从母版派生 |
| 全量门禁 | pass | `./scripts/check.sh`：`all gates: ok`（fmt、clippy、workspace 测试、JS 109/109） |
| 单人范围提案复核 | pass（提案层） | `review.md` 的「独立审阅 · 单人范围复核（2026-12-09）」；不代签真机、图标包验或 C24 |

## 本轮修复的真实缺陷

- `ImageRecipe::of` 未按人物区 `object_id` 核对附件，错配附件可能被正式计划接受；现在在编译边界拒绝。
- 分析准备用完整快照编译，带人物区或 LUT 槽时会要求下游附件先存在，违反「上游前缀独立」；新增 `ImagingSnapshot::without_person_regions()`／`upstream_only()`，分析走上游，打开方案只剥离人物区而保留 LUT 失联检查。
- 首次保存后会话方案 ID 为空，`confirm_person` 用空串条件写导致第二次确认被误判陈旧；`variant_info()` 在唯一方案时可安全回填并写回会话身份。
- `save_exact_variant_in` 对有名方案的 `variant_id` 与 `revision` 占位符参数顺序颠倒，条件写永远命中 0 行；已按两条 SQL 对齐。
- 首图旧档没有 `photo_source` 指针时，唯一方案行无法被读取，冷重开落入 `SourceChanged`；读取辅助改为仅唯一行时回退。
- 局部补丁没有随人物／LUT 槽更新文档 schema，确认后再修边会被 `UnsupportedSchema(6)` 拒绝；补丁整批归一化后同步 `effective_schema()`。

## 待办

- T14：从干净提交构建可唯一识别的 Release DMG，核包内 512／1024 图标并登记身份。
- T15：用同一 DMG 的 `.app` 完成断网单人真 GUI 主路径、Finder／Dock 图标与同包 RAW 计数。
- T16–T17：门禁复跑、实施摘要更新、合并主规范并归档。
