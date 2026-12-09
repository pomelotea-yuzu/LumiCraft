# C31 · 实施摘要 15 · 执行重开与同票重试的单一句柄限读（T07 尾段，2026-12-09）

## 本段做了什么

补上 T07 尾段的"执行重开与两种同票重试接同句柄限读"部分（D3）。交接指出：`export_inner`、`execute_frozen`、在办重试、终态重试和同步提交前复核仍走 io 的 `reopen_and_verify`——后者按路径另开句柄读，且在会话初开已建立 `prepare_source` 的"单句柄取上界 → 先租 → 同句柄限读"接缝之后，这条重开路径既留着"预占与另开句柄之间被替换/增长"的窗口，又完全不计 `Source` 账。

- `service/lib.rs`：新增 `reopen_verified(path, expected) -> (VerifiedBytes, BudgetLease)`——单一打开句柄 → 在该句柄上取长度上界 → 分配前按上界租 `Source` → `ReadOnlyInput::read_from` 同句柄限读 → 按既定身份核对。租约随核验字节移交调用方，持有到最后一次读取（解码）完成。io 层限长保证实际读入不超过已租额度。
- 五处调用点改接新接缝，并持有租约覆盖工作图解码期：
  - `export_exec.rs::export_inner`（旧单张出片重开）、`export_exec.rs::execute_frozen`（冻结票执行）；
  - `batch_export.rs::retry_active`（在办重试）、`batch_export.rs::retry_retired`（终态重试）；
  - `sync.rs::sync_commit_target`（组图同步提交前复核）。
- 移除 `lib.rs`／`export_exec.rs`／`sync.rs` 中已无用的 `reopen_and_verify` 导入。不改 io 层 `reopen_and_verify` 本身（它仍是 io 的公开核验入口与测试支撑）。

## 判据 → 结果 → 证据

| 判据 | 结果 | 证据 |
| --- | --- | --- |
| C31-04 执行重开/同票重试用同句柄限读，无"预占→另开句柄"窗口 | `pass`（service 层接缝统一） | 五处调用点全部改接 `reopen_verified`；`reopen_verified` 用 `read_from(file, declared)`，同一句柄取上界与读取 |
| C31-04 重开源字节分配前计费，随最后持有者退租，失败不泄漏 | `pass` | `reopen_verified_leases_source_until_last_holder`、`reopen_verified_rejects_same_size_replacement_without_leaking_lease`、`reopen_verified_refuses_over_limit_before_reading` |
| V03 同长度换源仍被拒、不发布、不改终态 | `pass`（未回归） | `reopen_verified_rejects_same_size_replacement_without_leaking_lease`（`io.identity.source_changed`）；既有 `export_reverifies_source_before_execution` 仍绿 |
| BR03 低额度用例（只收紧 Work）不受 Source 新租约影响 | `pass` | 全量 BR03 组 + 门禁 |
| 门禁 | `pass` | `./scripts/check.sh` = `all gates: ok` |

## 在途 / 未做

- T01 旧路径读写/分配基准仍未采：C31-03 的结构收益判定依赖它，本段只交付重开接缝与记账。
- T07 剩余：工作图租约**移交到量化/编码最后读取**仍属 T08 链（`preview_flow` 的 `to_srgb8` 在 `render` 的 `_scratch` 租约之外）——未做。
- T09/T10 尾段（C32 工作集/计费/回收接口显式暴露、并排/兼容单张/冻结 Original/Fit2048 正式入口反例）、T11/T12/T13 定向组、T15/T16 交付归档仍未做。
- 本段不改对外 API、帧格式、像素语义、预算上限与票据规则；不代签 C23/C32/C24。
