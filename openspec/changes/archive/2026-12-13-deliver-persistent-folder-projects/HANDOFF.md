# C27 · 持久文件夹项目与原片重连 · 交接

**状态（2026-12-13）**：已归档。T01–T12 完成；实施提交 `bb37949`（未 push）；全量门禁通过（208 node tests），同一 Release 构建的真 GUI 主串 10/10、无项目重连短探针 8/8，7 项定向集成测试全过。增量规范已并入 `folder-workspace` 与 `nondestructive-workspace` 主 spec。不代签 C23/C24。

## 交付内容

- **D1 项目是有序成员快照**：档库 v10 新增 `project`／`project_member` 两张表与索引（`archive/project.rs`）。`project_id`／`member_id` 为稳定 ID；成员存原生路径字节、预期完整 SHA-256（或 NULL=未核验占位）、相对候选路径、星标。仅「保存为项目」显式建库；临时组、目录打开都不建项目；同名用稳定 ID 区分、默认名可改。v8/v9 直升 v10 在同一事务补主体/天空、深度、项目结构后写终版号，不单独落 v9；新库直建同 SQL；失败整体回滚（见 `variants/migration.rs::migrate_v10`）。
- **D2 恢复保留失联成员、实际使用前验源**：`verify.rs` 提供同句柄、有界累计、可取消、拒绝非普通文件、路径不得越根的核验，结果显式区分可用／缺路径／内容不符／未核验／可重试。临时组一次成功验源后把可信绑定记到成员，保存项目复用；从没验过才首次读摘要。`prepare_source_expected` 在解码、查档、首存分类**之前**用同一份读入字节核对预期身份；缩略图、切图激活、比较非当前侧都按预期绑定核源，错件 fail closed 不降为普通无档。恢复按上次成员→保存顺序首个可用，自动回退不擦失联位置；星标与勾选不串。
- **D3 重定位精确绑定、不合并方案**：目录重定位只按根内相对候选核验（不递归、不越根），结果页列可重连／内容不符／未匹配；确认后 `relocate_bindings` 在同一事务按旧 `(路径 BLOB, 摘要)` 与查得 `source_id` 迁移档案定位、所有项目对同一旧绑定的精确成员引用，并各推进绑定代次；按**路径**核对目标占用（双表 + 其他已验成员），冲突整份拒绝，不同摘要同内容也不合并。无档成员只迁项目引用不造默认编辑。无项目旧档经 `known_sources` 选旧身份 + 原生选新文件重连，不建项目。跨项目共享同一旧绑定一起更新。
- **D4 正式入口、旧票只认原冻结绑定**：星标/位置写先在状态锁外完成可失败准备，条件 SQL 成功后才发布会话/工作区/队列；自动回退不写位置。重连提交后登记失效旧绑定并推进代次；清单装批、当前绑定、兼容单张实际入槽前都核对失效集合，未入槽旧准备过期，已入槽票执行/重试仍按原冻结定位。定位代次不进配方/显影/块键。
- **UI**：顶栏与空白态「项目…」「保存为项目…」「重连原片…」；项目列表（打开／定位项目文件夹…）、命名对话框、定位结果页（可重连原因、单张定位、打开项目）；`workspace_ui.js` 携带 projectId 与各代次；`project_controller.js` 纯函数供 node 复跑。

## 验证

| 判据 | 结果 | 证据 |
| --- | --- | --- |
| C27-01 | pass | `c27_projects`：保存/冷开范围精确、默认名、取消与重复建、v8 直升备份视图；GUI 主串保存 + 冷开 `gui.json` |
| C27-02 | pass | `c27_projects`：星标/上次照片恢复、跨项目同源共享方案、位置写条件；GUI 主串星标 DB 读回 2/2 |
| C27-03 | pass | `c27_projects`：目录搬移 + 同名替换不串档、单张重连内容核验、共享绑定跨项目迁移、占用冲突；GUI 主串定位结果「A 可重连／C 内容不符／1 张可重连」+ 短探针确认值读回 |
| 全量门禁 | pass | `./scripts/check.sh` all gates ok，208 node tests，clippy/fmt/hygiene 全绿 |

Release 构建身份见 `artifacts/c27-verification/build-identity.json`（sha 以文件为准）。脚本：`artifacts/c27-verification/gui/c27_gui.py`（主串）、`c27_reconnect_probe.py`（短探针）；原始结果 `gui/run/gui.json`（10/10）与 `gui/reconnect/gui.json`（8/8）。

## 已修真缺陷（实施中发现）

1. `migrate_v9` 原先用全局终版常量写 `user_version`，升版后会先盖终版号跳过项目建表 → 改为 v8/v9 直升 v10 的单事务合并步，写固定终版号。
2. 保存项目后内存工作区条目缺 `member_id`，导致后续打星/位置写无法把 photoId 映到成员 → 创建成功后回填稳定成员 ID 与预期绑定。
3. 重定位事务提交后又取一次连接锁读代次造成自锁 → 改为事务内读回。
4. 无档成员（没有 `photo_source` 行）重连时条件更新命中 0 行 → `source_id` 改 `Option`，无档只迁项目引用。
5. 无项目重连原用只迁档案的独立事务，漏更新其他项目对同一旧绑定的引用与代次 → 统一走完整 `relocate_bindings`（空 project_id）。
6. 项目命令冷启动未接档 → 各命令补 `ensure_archive()`，否则项目列表报 `service.fault.project.archive`。
7. 两处 SQL 占位符编号/参数个数不符（`relocate_root`）、测试断言规范路径 `/var` vs `/private/var` → 已修正。

## 边界与未测（如实保留）

- 真 GUI 只跑一条 Release 主串（保存→冷开→搬移→目录定位结果）加一条无项目重连短探针；目录重定位在结果页**确认落库**与「打开项目」、单张重定位落库后的再冷开由定向测试覆盖，不在 GUI 重演（原生定位面板 AX 慢且脆弱）。
- 项目状态条件写失败、同步/退出与重连的门位交错、清单装票先后、旧的/无摘要/占用冲突/过期等失败矩阵走 `c27_projects` 与既有 C22/C26/C32 定向契约，不另起 GUI 矩阵。
- 确认依赖在新定位上的实际解析、同构建同目标计划身份与一份新成片：重连后的成像身份未变（定位代次不进成像键），确认值读回由短探针 DB 断言；完整出片像素矩阵不重跑。
- 数据库失败注入的具体崩溃点（项目 DDL 后、终版提交前）用 v8 回滚视图 + 事务原子性定向验证，未做子进程 kill -9 的二次取证。
- C23 性能、C24 正式包升级/组图联验与放行不在本 Change 内。

## 证据索引

- 定向：`crates/lumicraft-service/tests/c27_projects.rs`（7 项）、`verify.rs` 单测 4 项、`project_controller.test.js`。
- 真机：`artifacts/c27-verification/gui/run/gui.json`、`artifacts/c27-verification/gui/reconnect/gui.json`。
- 启动已验证的本机 Release：仓库根运行 `./artifacts/c27-verification/bin/lumicraft-desktop-proto`（隔离 HOME，见脚本）；这不是 C24 的正式发布包。未 push。
