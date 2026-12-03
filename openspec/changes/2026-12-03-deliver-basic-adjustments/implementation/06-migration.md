# 06 · T06 旧档版本组与迁移

日期：2026-12-03。状态：**T06 完成**。`engine` 升到 `0.2.0`；查档按完整版本组与存档版本校验未归一化文档；合法旧档只读打开、下一次有效确认落新标签；不兼容记录整会话封存且旧构建拒绝覆盖。

## 1. 版本组与顺序

- `ENGINE_VERSION = "0.2.0"`（独立于包版本），`LEGACY_ENGINE_VERSION = "0.1.0"`。
- 接受组：`(engine ∈ {0.1.0, 0.2.0}, source_interpretation "1", raw_mapping null 或 "1", codec_policy "2")`，且普通图必须 `null`、RAW 必须 `"1"`；codec `"1"` 不在兼容入口。
- 查档顺序：精确路径＋摘要 → 行、schema、修订与完整版本组 → 严格 typed JSON → 按**存档版本**校验未归一化文档（key/类型/范围、实际源与几何）→ 返回记录（账本再归一化并建立，不写库）。
- 旧标签只允许三个旧 key；连零值的新 key 也拒绝；普通图旧白平衡只能是零或缺席。
- 原因码：`archive.legacy_key`、`archive.legacy_white_balance`、`archive.geometry`，其余沿用 `archive.image_versions`／`document_schema`／`document_corrupt`／`revision_invalid`。坏版本 JSON 归 `document_corrupt`，不再冒成写失败。

## 2. 封档与迁移

- 不兼容或存档不可用：打开时封档，且 `SaveQueue::attach` 之后**重新封**——此前 attach 会清 `sealed`，只剩 `Archive::save` 兜底，重试会一直转圈；现在整个会话内确认、保存、重试都被拒。
- 合法旧档：打开不写库、不带历史、保留修订与内容身份；下一次有效确认按原事务同时写修订+1 与新版本组。
- 旧构建（`fa1e05c`）读取迁移副本：版本组精确比较失败 → `Incompatible(ImageVersions)`，封档后保存被拒，行内容不变。

## 3. 证据

| 项 | 证据 |
| --- | --- |
| 旧标签接纳/拒绝矩阵 | `archive::tests::legacy_group_accepts_old_keys_and_refuses_new_key_or_ordinary_wb`、`legacy_geometry_codec_and_new_group_are_classified` |
| 迁移与封存（真实 SQLite/服务入口） | `edit_session::legacy_archive_opens_without_write_and_migrates_on_next_commit`、`incompatible_legacy_record_seals_session_and_never_overwrites`（连续确认到修订 6 > 存档 4，行字段不变） |
| 真实 C04 旧档 | `c05_legacy_real::real_c04_archive_opens_without_write_then_migrates`；日志 `artifacts/c05-verification/t06-real-migration.log`；旧档 SHA-256 `88821978330283e2…12e429`，迁移副本 `b421332708d06938…4f42a5`；两条记录 6→7 且 engine 写 `0.2.0` |
| 旧构建拒绝 | C04 工作树 `c05_old_build_gate::old_build_rejects_migrated_record_without_overwrite`；日志 `t06-old-build-gate.log`；探针差异更新为 `c04-probe.patch`（SHA-256 `8937864d232a9e1d…`，含该门） |
| 门禁 | `./scripts/check.sh` 全绿（`t06-gate.log`） |

## 4. 边界

- 未完成像素等价：旧档迁移后的像素与半透明锚点终验在 T31；本任务只证明文档、版本、修订与写入边界。
- 新增的 UI 提示沿用 C04 的稳定原因码展示（`archive.legacy_key` 等），未新增文案页面。
- `engine 0.2.0` 会让所有新快照与存档写新标签；C04 旧库在 T02 基线采样时仍是 0.1.0，读取路径已覆盖。
- 损坏/不兼容记录仍由存档写入口在整个会话内拒绝；T18/T30 再验前端交互与跨会话表现。
