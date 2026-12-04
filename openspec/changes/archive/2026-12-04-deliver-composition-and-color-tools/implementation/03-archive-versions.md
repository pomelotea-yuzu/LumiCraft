# 03 · 存档版本组合与迁移（T03）

日期：2026-12-04。范围：D3／C06-05 的存档部分。不包含快照字段（T06）、桌面回执（T07）
与任何界面；SQLite 结构不变，也不批量改写旧行。

## 做了什么

- **版本**：`ENGINE_VERSION` 升到 0.3.0；新增 `PREVIOUS_ENGINE_VERSION = "0.2.0"`（C05），
  `LEGACY_ENGINE_VERSION = "0.1.0"`（C04）。`ImageVersions::is_supported_group` 接受三档，
  新增 `accepts_document_schema`：
  - schema 1 ↔ engine 0.1.0／0.2.0；
  - schema 2 ↔ engine 0.3.0；
  - 其余组合（含未来 schema／引擎）一律不认。
- **v1 文档**：core 新增 `LegacyDocument`（schema 1，四字段，`deny_unknown_fields`），
  提供 `from_json`／`to_json`／`validate`／`into_current`。`validate` 先按**当时的白名单与
  S 网格**校验原文，`into_current` 才映成零构图、中性曲线与颜色，裁框与渐变原样保留。
- **查档顺序**（`archive::lookup`）：行 schema 合法 → 修订 > 0 → 版本组可读 →
  **行 `document_schema` 与 JSON `schema` 一致** → schema 是已知档位 → 组合自洽 →
  按各自规则校验原文 → v1 迁读 / v2 直接用。任一失败封档，绝不用默认文档替换。
  新增两个不可解释原因：`SchemaMismatch`（`archive.schema_mismatch`）、
  `VersionCombination`（`archive.version_combination`）。
- **写侧不变量**：`save` 只接受与文档 schema 配对成功的版本组（否则
  `service.archive.write_failed (document_version)`，属编程错误），避免"读到什么写歪什么"。
- **几何**：v2 走 `EditDocument::validate`（T02 的 `FrameGeometry`）；v1 走
  `crop.validate(S 尺寸)`，与 C04／C05 当时的语义一致。
- **接续**：打开只迁读、不写库；下一次有效确认才落 schema 2 + engine 0.3.0。

## 证据（判据 → 结果 → 命令）

| 判据 | 结果 | 命令／用例 |
| --- | --- | --- |
| schema 与 engine 的合法配对、未来版本不认 | pass | `cargo test -p lumicraft-core document_schema_and_engine_must_be_a_known_pair` |
| v1 解析/校验/迁读（零构图、中性颜色、旧框原样） | pass | `cargo test -p lumicraft-core legacy_documents_parse_validate_on_the_source_grid_and_map_to_neutral_slices` |
| 合法 C05 旧档可读、读时不写、下一次确认落新版并接续 | pass | `cargo test -p lumicraft-service --test edit_session legacy_archive_opens_without_write_and_migrates_on_next_commit` |
| C04 标签只认三个旧 key、普通图白平衡只能为零 | pass | `cargo test -p lumicraft-service --lib legacy_group_accepts_old_keys_and_refuses_new_key_or_ordinary_wb` |
| 旧几何越界、编码策略不符、新组合正常 | pass | `cargo test -p lumicraft-service --lib legacy_geometry_codec_and_new_group_are_classified` |
| 旧文档配新引擎／新文档配旧引擎／行与 JSON schema 不一致都拒绝 | pass | `cargo test -p lumicraft-service --lib previous_schema_migrates_on_read_and_version_mixes_are_refused` |
| v2 记录的构图几何在读档时复核（缺框、框越出源四边形） | pass | `cargo test -p lumicraft-service --lib current_documents_are_geometry_checked_on_read` |
| 坏档封档后重试不覆盖 | pass | `cargo test -p lumicraft-service --test edit_session incompatible_legacy_record_seals_session_and_never_overwrites` |
| 真实 C04 旧档（0.1.0、普通图＋NEF 两条）读时不写、迁移后落 schema 2／0.3.0 | pass | `C05_LEGACY_DB=$PWD/artifacts/c05-verification/c04-baseline/lumicraft.edits.sqlite3 C05_MIGRATED_OUT=/tmp/c06-t03-migrated.sqlite3 C05_ORDINARY=$PWD/artifacts/c05-fixtures/c05_alpha_canonical_o6.png C05_RAW=$PWD/datasets/raw-samples/_DSC3073.NEF cargo test -p lumicraft-service --test c05_legacy_real -- --ignored`；副本留在 `artifacts/c06-verification/t03-migrated-from-c04.sqlite3`（修订 6→7、裁框与曝光原值保留、framing 零、曲线与色域中性） |
| 门禁 | pass | `./scripts/check.sh`（fmt／clippy -D warnings／全 workspace 测试／Node 37 条／洁净度） |

## 边界与已知缺口（如实）

- **`c05_legacy_real` 已用本机真实 C04 旧档跑过**（见上表，含 NEF RAW 与普通图两条）；
  `c05_restart_roundtrip` 的 C04 像素等价支路仍**未跑**（需导出与基线帧，属 T11/T12），
  那两个文件的"迁移后 engine／schema"断言已按 0.3.0／2 更新但尚无实测。
- 真实迁移只在**副本**上做：`artifacts/c05-verification/` 里的原始旧档未被改写。
- **旧行不批量改写**：只有用户下一次有效确认才覆盖那一行；其余旧行保持 schema 1 原样。
- **跨 engine 不复用缓存**：engine 进 `develop_key`，升级后 RAW 工作图缓存全部失效，
  这是预期行为（设计 §D3 明说"不要求跨 engine 复用旧缓存"）。
- **成像身份仍不含新字段**：`ImagingSnapshot`／`RenderPlan` 还没接曲线、颜色混合与构图角
  （T06），所以同一张图改这些编辑暂不改 `imaging_id`——本任务只负责"读档不丢、写档不乱"。
- **v1 的裁框仍是 S 坐标**：迁读后零构图，G 与 S 逐像素对齐，因此不需要重算；若以后允许
  给旧档直接补非零构图角，必须先按 S→G 重算裁框（T02 的 `reframe_crop`），不能只改角度。
