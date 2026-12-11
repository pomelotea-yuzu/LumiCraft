# UI03 · T01 基线与输入锁定（2026-12-11）

## 起始状态

- 基线提交：`e24477e15424ebcf242bc3087c28a414e9253c98`（`docs(spec): 建立 V2 组图与交付交互收口变更`）。
- 起始工作树：干净（无未提交改动）。
- 提案状态：双审放行（审阅 A 二轮、审阅 B 三轮均无剩余阻塞），14 条首轮意见关闭；本轮为授权实施。

## 输出与隔离目录

- 实施摘要与证据索引：`openspec/changes/2026-12-11-refine-group-delivery-ui/implementation/`。
- 原始日志、截图、成片、隔离库：`artifacts/ui03-verification/`（本轮新建）。
- 不把原片、私有素材、安装包留在 `target/`；真机构建身份另存并登记摘要。

## 960×640 内容区与取尺

- 沿用 UI04 的 WebView 实际内容区口径：`innerWidth/innerHeight` 与 `geometrySnapshot()`（`production.js` 的 `prod_gui_geometry` 入参），不以 AX 外框代替。
- 焦点证据沿用 UI04 `ui04_panel_focus.py` 的 `:focus-visible` 见证与真实 `native_key`，不用 `AXPress` 代替真键盘。脚本在 `artifacts/ui04-verification/gui/`；脚本本体在用户工具目录 `~/Developer/tools/uiauto/`（非仓库）。

## 固定输入（A/B/C）

在 `artifacts/ui03-verification/` 的隔离目录内固定一份有序组图，清单顺序即 A、B、C：

| 角色 | 文件 | 来源与许可 | 用途 |
| --- | --- | --- | --- |
| A（当前／来源） | C03 合成 PNG（`artifacts/c03-fixtures/` 中已登记的一张普通 RGB） | 本仓已登记合成夹具，可复用 | UI03-01 勾选与键盘；UI03-02 来源已确认值；UI03-03 当前出片 |
| B（目标／两套方案） | `datasets/raw-samples/_DSC3505.NEF` 或 C26 已用同名已登记 NEF | `artifacts/c25-fixtures/`、`c26-verification` 已登记，许可复用 | UI03-02 两套已存方案、非当前方案待同步值与未选字段；UI03-03 已勾选出片 |
| C（续修目标） | C03 合成 PNG 另一张或 C25 已登记样本 | 同上 | UI03-04 切图续修与回看 |

- A 预置一个可核对的基础调整值（确认修订）；B 两套方案中，非当前方案预置一个与 A 不同的待同步值和一个未选字段值，当前指针保持在默认方案。
- 仅锁定前置；最终路径、方案头与指针真值在 T11 用一次只读检索核对，不在锁定阶段写入存档。

## 当前命令与结果类型核对（源码）

| 命令 | 入参 | 结果 | 落点 |
| --- | --- | --- | --- |
| `prod_sync_begin` | `SyncRequest`（来源图/激活/上下文/基修订/方案/目标 choice/keys/lut） | `{id,targets,activationId,editContext,keys}` | `production/presets.rs` → `sync.rs::sync_begin` |
| `prod_sync_status` / `prod_sync_stop` | `id: u64` | `SyncBatch` wire / `{stopped}` | 同上 |
| `prod_export_manifest` | `ExportManifestRequest` | `ExportManifest`（含 rows 的 kind/revision/token/reason） | `production/export.rs` → `export_manifest.rs` |
| `prod_export_begin` | `BatchExportRequest` | `ExportBatch` wire | `production/export.rs` → `batch_export.rs::export_begin` |
| `prod_export_status` / `prod_export_stop` | `Option<u64>` / `u64` | `ExportBatch` wire / `bool` | 同上 |
| `prod_export_retry` | `batchId, photoId, targetDir` | `ExportBatch` wire | `batch_export.rs::export_retry_with_worker` |
| `prod_publish_reconcile` | 无 | `{available, items}` | `lib.rs::reconcile_publishes` |

审阅 A 已在源码层定位 6 项 P1 缺口（R01 来源绑定、R02 目标确切头、R03 NoRecord 首存、R05 Current 身份、R06 重试尝试/派工、R07 退役重试保批），均为本轮实施范围，落在既有正式入口的接纳/条件写/派工边界，不改文件格式、档案结构、批位配置或发布契约。

## 停点登记

本阶段未发现需要新样片或扩大到工作区持久化／调度契约的缺口；若后续任务触发，按提案停点说明并等待用户决定，不以减验收填补。
