# C26 · 每图多方案与同图比较 · 交接

日期：2026-12-08。状态：**T01–T16 全部完成，交付方正式 macOS Release 串联通过**。`C26-01～04` 有定向自动化和真 GUI 证据；全仓门禁 `./scripts/check.sh` 为 `all gates: ok`。本 Change 不替代 C24 正式安装包放行，也不改判其他 Change 的未测状态。

## 交付内容

- 存档升到 v3：持锁识别旧版本，先做可读回的一致 SQLite 备份，再单事务迁移默认方案；`photo_source` 保存当前方案指针，`photo_edit` 保存 `source_id/variant_id/variant_name/revision_token`。V1/V2 编辑的修订、文档、crop、局部落点与原片摘要保持。
- 同一原片可另存命名方案、切换、重开接回；确认、撤销、重做、保存队列、预览、试用和迟到状态都按方案与激活隔离。手势草稿不写存档。
- 同步与批导出以展示过的来源／目标方案和修订为准，目标冲突逐项报告；出片按逐图清单冻结并在接纳边界核对方案与 token。兼容单张入口缺凭据或身份陈旧时拒绝。
- 桌面新增方案条、页面内命名面板与同图并排比较；两侧共享 Fit/Region，按会话、侧别和意图独立接纳帧，100% 对设备像素。续修走普通方案切换，原「前／后」保持独立。
- 实现期修复：方案回执保留组图投影；并排左右映射；方案切换后会话内部身份被空值解释器抹掉导致 UI 显示 A 而出票判陈旧。三处均有定向断言。

## 证据

- T01：`artifacts/c26-verification/t01/baseline.json` **16/16**；`bbf5c8b` 生产配置 Release 旧库 revision 119→123，两份同目标 PNG 字节一致。
- T15：`artifacts/c26-verification/t15/gui.json` **33/33**；旧库升级备份、旧效果跨构建 RGB 最大差 0、A/B 独立、重开、并排 100%、续修、第二张同步与所选出片独立读回全通过。
- 定向：`crates/lumicraft-service/tests/c26_variants.rs` 4/4；Node 控制器测试与 Rust 全量门禁通过。
- 构建与启动：见 `artifacts/c26-verification/README.md`；最终 C26 Release sha256 `fd0bf30f2a9caea95392712b46ea7cdb382277ba14fe44abb4a1f1ff1047d47a`。

## 支持边界

本 Change 只承诺已完成并留证的路径：旧 v2 库向 v3 的迁移、同图默认方案与一个命名方案的独立编辑、两条已测方案的重开与选择、代表 RAW 上的跨构建旧效果对照、组图第二张的按项同步与所选出片、并排比较与续修。可控故障、范围组合、竞态、重试矩阵仍以 T12–T14 为准；更多方案数量、真实供应者、桌面重试按钮、跨构建大规模像素矩阵和正式安装包放行不因此 Change 改判。

## 接手点

- C30：`session_flow::accept` 已把 `(canonical_path, sha256, variant_id, revision_token)` 作为同一提交边界；`archive/variants.rs` 提供精确条件写与冻结行读，可直接承接快照接缝，不要让 UI 从存档指针反推会话身份。
- `export_ui.js`／`export_controller.js` 已把方案身份纳入确认上下文；新增出片入口必须沿用 `export_begin` 展示清单核对，不能回读实时值补齐。
- 桌面方案回执用 `prod_variant_receipt` 保留组图投影；不要用 `prod_open` 替代，否则组图激活会被单图入口顶掉。
- 增量规范已并入 [photo-edit-variants](../../../specs/photo-edit-variants/spec.md)，并修订 [export-workflow](../../../specs/export-workflow/spec.md) 的 C26 接纳契约。
