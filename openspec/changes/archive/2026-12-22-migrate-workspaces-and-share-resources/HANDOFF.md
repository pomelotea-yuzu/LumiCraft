# V3-26 · 完整备份与资源迁移 · 交接

2026-12-22 · 已归档。以下保留实施时的交接记录，后续补测与已知缺口见[归档说明](tasks.md#归档说明)。

交接时的状态为**核心逻辑、服务层入口、Tauri 命令与前端控制器完成；定向测试、clippy/fmt 与全量 `./scripts/check.sh` 全绿（`all gates: ok`，连续 3 次）；真机 GUI 逐项走查受环境权限限制未做**。期间暴露的 V3-25 出片接纳竞态已由 `d635c8c` 修复。本 Change 不改判其他 Change 的未测状态。

## 交付内容

### 完整备份目录包（`backup/bundle/`）
- **1.1 类型化依赖清单** `manifest.rs`：从已提交档库一致快照只读扫描原片／配对／组图／选片／历史步骤／保存点／排版与模板修订／生成对象／冻结队列／字体与模型／LUT，按字节身份 + 定位提示 + 引用来源聚合；只被旧保存点或待续行引用的素材同样归集。稳定 JSON 序列化。
- **1.2 归集规划** `collect.rs`：把清单解析为待复制载荷，LUT 按字节摘要核验、合成素材按内容身份、原片可选携带，缺件与内容变更单独标注，同字节去重保留各绑定。
- **1.3 可迁移偏好** `preferences.rs`：允许字段白名单（常用工具/快捷键/双格式默认/界面/导出默认），过滤机器路径与服务配置，服务启用与 Keychain 不入包；版本化读写与恢复默认值，目标档库保持停用。
- **2.1 目录包** `package.rs`：`manifest.json` + `snapshot.sqlite3` + `payload/` + `preferences.json`，同卷独占暂存、逐项摘要核验、无覆盖发布、载荷路径拒绝绝对/越界/链接/重复。
- **2.2 预检** `restore.rs`：清单/快照/逐项载荷核验，区分声明缺件/外部引用/实际损坏/格式不兼容，一次性票绑定已验暂存，换选清旧票。
- **2.3 重绑定** `rebind.rs`：候选库按 (旧路径, 摘要) 精确迁移，保留来源 ID/修订/RAW-JPEG 身份，同名异内容与离线配对保持原引用，目标冲突整份退回。
- **2.4 归属与裁决** `provenance.rs`：跨卷文件可见前登记操作/卷/预期身份/复用项，库未提交保留旧库，卷离线/身份存疑保留双方停写，只回收本次发布且未改动的文件。
- **2.5 队列迁移** `queue_migration.rs`：已完成/待核对/可续/缺件分行，持久暂停、新尝试身份单调，旧路径与账本只读核对。
- 服务层入口 `bundle_inventory`/`bundle_publish`/`bundle_precheck`/`bundle_confirm`/`bundle_cancel`，独立恢复票字段，复用 C29 写入门位与整库可回退切换。

### 资源与空间
- **3.1** `resource_library.rs` 统一资源目录：分类/搜索/收藏/重命名，元数据操作不改内容身份与冻结引用。
- **3.2/3.3** `share_package.rs` 显式派生 + `share_import.rs` 预检导入 + `share_flow.rs` 文件闭环：版式默认携带，私人文字/节点名/标识/素材逐项勾选，图像去元数据改绑新身份，预览与清单同源；相同内容复用、同名异内容保留、缺字体保留结构、预览键门与失败不部分写入。
- **3.4** `thumbnail_cache.rs` 可重建盘缓存：内容身份+规格命中、软限额 LRU、位置切换、活动项待释放、离线不显示为零、只清理归属明确的条目。
- **3.5** `resource_removal.rs` 移除影响预览：当前/历史/冻结票/进行中备份/旧档备份引用检查，未核清保留，非受管只隐藏。

### 桌面接线
- Tauri 命令 `production/bundle.rs`、`production/share.rs` 注册；前端 `bundle_controller.js`、`share_controller.js` 纯状态控制器与备份对话框 DOM 接线（`production.html`/`production.js`）。

## 证据

- Rust 定向测试：V3-26 新增 9 个模块约 79 个测试全通过（`cargo test -p lumicraft-service --lib backup::bundle|resource_library|share_package|share_import|thumbnail_cache|resource_removal|share_flow`）。
- 前端 Node：679 个全通过（含新增 `bundle_controller.test.js` 9、`share_controller.test.js` 6）。
- clippy `--all-targets -D warnings`：`lumicraft-service`、`lumicraft-desktop-proto` 均干净；`cargo fmt --all` 干净。
- 全量：`./scripts/check.sh` = `all gates: ok`（679 node + Rust + clippy + fmt + hygiene），连续 3 次通过。
- 本地提交：`4f0abc7`（数据地基）、`2ddc7ce`（发布与恢复）、`00a5f2b`（资源与空间）、`8a151ae`（桌面接线交付）、`d635c8c`（V3-25 出片接纳竞态修复）；未 push、未打 tag。

## 支持边界与未测

- **已修复的既有竞态**（非 V3-26 引入）：全量并行时 `v325_export_freeze.rs::corrupted_generative_object_blocks_its_row_and_other_row_continues` 偶发 `Stale("manifest.current")`，在改动前基线 `da8e4e9` 亦可复现。`d635c8c` 修复了 All 范围出片接纳的误判：当前方案 token 空时查档库严格表头，后台保存刚落盘的同修订记录被当作陈旧清单；现在同修订放行、异修订/不可用仍拒绝。修复后压力 10/10、全量连续 3 次绿。
- **真机 GUI 未走查**：辅助功能授权／前台遮挡限制使原生文件面板与多步桌面交互无法稳定自动化。命令层与纯逻辑控制器测试覆盖核心判据；含原片跨盘恢复、RAW/JPEG 选片与组图、断网重开等需在有 GUI 权限环境人工验收。
- **偏好恢复单命令入口**：控制器支持 `restorePreferences` 单独重试，尚未接独立 Tauri 命令；偏好随发布携带、随预检展示 `hasPreferences`，恢复应用层留待 GUI 接线。
- **分享完整 GUI 闭环**：派生/预检命令已注册，载荷源路径映射与目录写回的界面接线未做（纯逻辑与文件闭环有单测）。
- **缓存与移除的真实接入**：`thumbnail_cache.rs`/`resource_removal.rs` 是决策内核，尚未接到选片缩略图生成路径与资源页删除按钮的实际调用。

## 交接时的接手点

- 完整备份的**实际文件复制**由 `collect::plan` 给出 `copies`，`package::publish` 已实现写出；跨盘恢复的候选库需在 `bundle_confirm` 前先跑 `rebind::rebind_originals` 把携带原片落到用户选定 Finder 目录并重绑定——当前 `bundle_confirm` 直接复用了快照切换，重绑定步骤待 GUI 流程串联。
- `provenance` 的 `files` 当前只登记载荷相对路径，跨卷 Finder 目录的绝对路径与实时摘要核对需在桌面接线时填入。
- 偏好恢复的应用层：`preferences::from_json` + `apply_to` 已就绪，缺一个 `prod_bundle_restore_preferences` 命令把已验暂存偏好写入界面投影。
- 归档时已将四份增量合入[能力规范](../../../specs/README.md)。
