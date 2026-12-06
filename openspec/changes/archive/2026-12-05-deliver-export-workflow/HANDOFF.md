# C11 · 交付交接

日期：2026-12-06。C11 实施完成并归档；这一页给 **UI03／C12** 接手。判据与未测状态以
`implementation/verification.md` 为准，本页只写接口边界与踩过的坑。

## 交付了什么

- 一个导出入口：当前／所选／整组，PNG／JPEG，原尺寸／长边 2048，原生目录选址。
- 冻结票：当前项从同一状态锁取确认文档；非当前项从一次存档只读事务截原始行，探源后按
  （规范路径，摘要）精确匹配；草稿、试用、后续确认与勾选变化都不进票。
- 共用执行器 `EditorService::execute_frozen`：Full 分带输出与 Fit 共享执行后按实际尺寸编码；
  单张旧入口仍保留，新面板统一走批次。
- 单工作位批次：逐项状态可查、可停止，发布以 `hard_link` 为准；可恢复失败项可换目录重试，
  票在终态后保留于 `retired_batch`，源变化不重绑。

## 给 UI03／C12 的接口与边界

| 主题 | 接点 |
| --- | --- |
| 服务 API | `EditorService::{export_begin, export_drive, export_start, export_status, export_last, export_stop, export_retry}`；请求与票在 `crates/lumicraft-service/src/batch_export.rs` |
| 桌面命令 | `prod_export_begin`／`prod_export_status`／`prod_export_stop`／`prod_export_retry`；事件 `prod-export-batch`；面板在 `production.html` 的 `export-dialog` 与 `export-result` |
| 顺序 | 服务按 C09 `workspace.entries` 顺序展开并去重；所选包含当前图；**不用** C10 的 `orderedTargets()`（它排除源） |
| 存档 | 冻结视图 `Archive::frozen_rows` 与隔离解释 `Archive::lookup_frozen` 共用 `interpret_record`；坏档只报本项，不封库、不回退基线 |
| 目标命名 | 整批先保留源 stem 自然名，冲突加 `-2`／`-3`，避开其它自然名，不探测磁盘；原片别名在接纳与执行前拒 `target_is_source`，磁盘别名由 `Staged` 不覆盖裁决 |
| 预算 | 批次只占一个工作位；Fit 用 `target_temp_bytes` 与 `lease_source_scratch` 按实际出图收账，预算不足可重试 |

## 踩过的坑

1. **死锁**：`export_begin` 曾经持 `state` 锁又调 `snapshot_of_confirmed`（内部再锁 state）。
   现在在锁内直接 `snapshot_with_document(ledger.confirmed(), revision)`，不在锁内二次取锁。
2. **retry 与工作位**：`export_drive` 终态就释放工作位；若只把票留在 `last_batch`，重试拿不到票。
   现在 `retired_batch` 单独保留票，重试只恢复指定失败项。
3. **命名**：源文件名带后缀（`a.jpg`）必须先取 `file_stem` 再加输出后缀；直接用整个文件名会得到
   `a.jpg.png` 并错占自然名。
4. **停止口径**：`stopped` 要在驱动循环观察到停止时写入批次状态，不能只在 `export_stop` 里改标志；
   已发布项以 `hard_link` 结果为准，停止不回滚。
5. **Fit 不能只换目标**：`plan.output_extent` 是构图 O 网格；必须 `execute_plan_with_stages`
   真正缩图，再按 `target_extent` 的实际尺寸编码。

## 证据与未测

- `implementation/verification.md`：C11-01～05 的自动化与门禁证据，9 条 C11 集成测试、4 条 UI
  纯函数测试、`./scripts/check.sh` 全绿。
- 未测：真实 Release 20 张混合组肉眼计数、原生面板迟到选址、RAW 混合组独立读回、原片软硬链接
  别名与提交前竞争、资源计量边界。不因归档改判，也不代签 C12 发布性能基线。
- 增量规范并入 `openspec/specs/export-workflow/spec.md`。
