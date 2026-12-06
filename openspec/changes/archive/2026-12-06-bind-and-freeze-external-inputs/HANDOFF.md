# BR02 · 交接

日期：2026-12-06。任务 T01–T10 全部勾选；判据 BR02-01～05 全部 `pass`，逐项证据见 [implementation/verification.md](implementation/verification.md)。增量规范并入 `openspec/specs/external-imaging-inputs/spec.md`。

## 交付

- `ImagingSnapshot.external_refs` 把「输入槽 + 规范内容 ID + 解释版本」带入身份；`RenderPlan::compile_with_inputs` 是唯一带绑定的编译入口，无绑定带引用直接失败，显影缓存键不受影响。
- core 的 `external.rs` 定义规范样点表、存储轴序／字节序还原、有限值校验与摘要；`SampleStage::apply_color` 在曲线之后、颜色混合之前消费已绑定内容，解释版本决定读哪一行。
- service 的 `external.rs` 负责定位、限量读取、解码后核对与逐份租约；`BudgetKind::External` 单列字节额度，原字节／解码临时量重叠计峰值，规范表随最后一个持有者归还。
- 预览先登记上下文与序号、锁外准备、入队原子复核；C11 接纳时逐项冻结，单工作位只领取就绪票，在办重试由原驱动重新领取，终态只保留轻量原票，锁外重验后再安装。

## 接手（C13）

- 在 `lumicraft-core::external` 扩真实表类型与解释适配；不要改 `ImagingSnapshot` 身份分界或让执行侧按路径找料。
- 在 `lumicraft-service::external` 接实际定位器和格式适配器，保留按解码后规范内容核对的口径；`set_external_provider_for_test` 只是隔离测试接线，不是产品入口。
- 预览接线看 `EditorService::prepare_preview_inputs` 与 `PreviewGate::{begin_prepare,finish_prepare}`；冻结与重试看 `batch_export.rs` 的 `ExportTicket.inputs`、`export_begin`、`export_drive`、`export_retry`、`retry_retired`。

## 边界与限制

- 只验证一类自研合成 `f32` 样点表、两个受支持解释；不覆盖 `.cube`／图集、真实颜色域、格式适配、资源目录、导入界面、持久化引用或旧档迁移。
- 未接桌面重试接线、真实 GUI、RAW 与跨构建 PNG 对照；历史未测项不改判，不冒认 C13 已通过。
- 门禁 `./scripts/check.sh` 全绿（含新增 5 条 BR02 集成测试）；未 push、未打 tag。
