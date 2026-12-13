# C29 · 实施摘要与交接

> 只写结论与本机证据路径，不复制日志／截图正文。当前构建身份见下，产物在
> `artifacts/c29-verification/`。本记录不代表归档或 C23／C24 放行。

## 构建身份与离线启动

- Release 二进制：`artifacts/c29-verification/bin/lumicraft-desktop-proto`
- SHA-256：`db2330b8662d6adac93171ea7f7cef046fac7543b77362c86eea9a67b76d0fde`
- 构建：`cargo build --release -p lumicraft-desktop-proto`（macOS，同构建跑 GUI 与定向）
- 真 GUI 以隔离 `HOME`（`artifacts/c29-verification/gui/run/home`）启动，二进制从
  `artifacts/c29-verification/bin/` 直接运行；主串脚本
  `artifacts/c29-verification/gui/c29_gui_main.py`，结果 `.../gui/run/result.json`。
- 原生文件面板在 CGEvent 键盘下不可达：T11 用 `LUMICRAFT_C29_BACKUP_SAVE` /
  `LUMICRAFT_C29_BACKUP_OPEN` 预置路径跳过面板，但创建／预检／确认仍走正式服务命令与
  真封装文件，不绕过任何校验。

## 判据 → 结果 → 证据

### C29-01 一致快照可冷开并继续编辑

- **结果：通过（定向）＋ 通过（GUI 前段）**。
- 定向 `crates/lumicraft-service/tests/c29_backup_restore.rs::c29_01_backup_diverge_restore_cold_read_and_rewrite`
  用正式写入路径录入具名项目、确认值、预设并落定，备份后在 WAL 之外分叉现库到新值，
  预检→确认整库恢复→冷开读回备份值（不是分叉值）→再编辑读到新的持久修订。
  同一夹具还覆盖项目／方案／预设／文档内容的逐项读回与"再写"。
- GUI `c29_gui_main.py` 前段：空白态「备份与恢复…」入口可见（`c29-01_blank_entry_visible`）、
  原生选址创建备份并见回执（`c29-01_backup_created` / `backup_receipt`）、确认面显示
  备份时间／项目数／方案数与固定影响文案（`c29-01_confirm_summary_meta` /
  `confirm_impact_notice`）、确认退出（`restart_required_exit`）、重开后项目与档库可读
  （`project_after_restore` / `cold_read_db`）。14/14 PASS。
- 权威边界：`backup/format.rs` 只封装 SQLite 快照（含已提交 WAL），不含原片／私有素材／
  缓存／草稿／成片／发布账本；`backup_workspace_dir` 拒绝应用数据目录内的目标，
  `create` 用 create_new 占位 + 原子换名，不覆盖既有备份（format 单测覆盖）。

### C29-02 校验失败或切换中断不替换当前库

- **结果：通过（定向＋进程）＋ 通过（GUI 确认面）**。
- 预检：`backup/format.rs` 流式核头／长度／封装／摘要、拒裸 SQLite／版本不符／尾随内容；
  `backup/schema.rs` 先枚举 `sqlite_master` 拒绝视图／触发器／虚拟表／额外对象，再核
  v10 两种合法 `photo_edit` 列布局与索引语义；`backup/inspect.rs` 先取 `LENGTH()`／尺寸
  乘积做预算（物化前拒超限），再核版本组合、当前方案／上次成员／对象引用的正向关系。
  定向 `c29_02_rejects_corrupt_and_swapped_candidate_without_touching_db` 覆盖截断、
  裸库、换选防调包；`inspect` 单测覆盖断引、字段超限、合法空库。
- 门位：`backup/gate.rs` 的 `WriteGate` 在确认头推进前 `admit`（已接入 `EditorService::commit`），
  持到入队结算；维护先 seal 再 drain，未结算或未解决失败都不取快照／不切库。单测覆盖
  "空队列但失败未解决仍阻断"。
- 切换：`backup/switch.rs` 实现准备／提交／完成／回退／待裁决状态表；`Archive::switch_locked`
  在**同一个 WorkspaceLock guard** 下 checkpoint（核 busy=0）、显式关闭 SQLite 连接后才
  把档库目录交给文件切换；安装件与留存件不同 inode，阶段记录原子换名并同步父目录。
  进程脚手架 `tests/c29_switch_crash.rs` + `src/bin/backup_child.rs`：安装前强杀→回退旧库、
  安装后提交前强杀→只见准备记录回退、提交后强杀→读回候选并落实 done、不可裁决记录→阻写
  且不新建空库。4/4 PASS。提交同步失败停在 PendingDecision（单测覆盖，重启读有效提交
  落实，不盲回退）。

### C29-03 外部依赖按原身份接续

- **结果：部分通过（定向＋GUI 失联入口）；如实边界见下**。
- LUT 重绑：`lut.rs::publish_rebind_object` 改为先验规范内容、向**全新无覆盖路径**发布并
  条件切索引，失败只清本次文件；恢复后旧的 `v1` 指针与后来 `v2` 对象可共存不互删
  （R07）。`c13_local_lut` 全部回归通过。
- 私有图层：`composition_asset.rs::LocalFileCompositionProvider` 接正式本机文件读取，从
  **确切方案素材引用的 locator** 定位（相对应用数据根解析、拒绝对路径与逃出根），有界
  读取、解码为规范线性 RGBA，身份由装配层按样点重算而非 provider 自报；`relink_composition_asset`
  先经 provider 验同、错件即时拒绝且档内定位不动，同内容走 `publish_relocation` 按方案头
  条件持久化定位（locator 不进成像身份，普通 commit 会判同值，故有专门强制新修订路径）。
  定向 `tests/c29_composition_asset.rs` 3/3 PASS：按定位读取、同名异内容拒绝且逃出根拒绝、
  错件不改档＋同内容重绑后定位落库。正式 provider 在 `attach_archive` 时安装，测试注入优先。
- 预览／出片失联 fail-closed 沿用既有 `resolve_composition_binding` / `verify_patch_resources`
  的正式规则；恢复不回写发布账本、不复活旧队列（本 Change 未触碰这些路径）。
- GUI：`c29-03_disconnected_relink_entry` 验证搬移组图目录后重开显示「重连原片…」入口与
  项目状态占位。14/14 主串 PASS。

## 门禁

`./scripts/check.sh` 全绿：hygiene、fmt、clippy（`-D warnings`，全工作区全目标）、
cargo test（全工作区）、node 217 项（含新增 `backup_controller.test.js`）。
C29 新增 Rust 测试：format 4 + schema 2 + inspect 3 + gate 3 + switch 4 + flow 3
（lib 单测）＋ `c29_backup_restore` 3 ＋ `c29_switch_crash` 4 ＋ `c29_composition_asset` 3。

## 未测／受阻与限制（不冒充通过）

1. **GUI 夹具未造两方案与非中性确认值**：确认面显示「方案 0 个」，前段没有通过 AX 造
   两套不同确认值方案与生效 LUT 后用 PNG 出片对照（AX 精确造值与另存方案在本轮未稳定）。
   两方案／确认值／预设／文档的完整往返由 `c29_backup_restore` 定向覆盖，像素级基线／
   最终 PNG 逐通道对照**未在 GUI 重跑**，按提案边界记为定向覆盖而非 GUI 通过。
2. **真 GUI 只走通「从备份恢复」腿**：空白态入口可见已验，但未在同一主串里从工作区态
   再次发起恢复；创建备份腿已走通。门位／故障／进程屏障全部在定向与进程脚手架覆盖。
3. **外部素材搬移的 LUT 与私有层错件重绑**：已在定向验证 `v1` 指针与 `v2` 文件共存、
   同名异内容拒绝、同内容接回；但"接回原片但 LUT 仍失联时取正式预览与出片均明确失败、
   健康成员照常打开"的**组合 GUI 腿未跑**（既有 fail-closed 单测覆盖资源校验，未在此
   重演预览／出片整链）。
4. **进程强杀不代签断电实测**：所有中断是 `abort()`/kill 的阶段强杀，非真实掉电。
5. **C19 私有图层的原生右栏定位未接线**：`layers_controller.js` 未接入 `production.js`，
   本轮做的是服务层正式 provider＋条件保存与按层诊断，GUI 未暴露逐层定位按钮；R10 的
   GUI 定位入口记为未覆盖，服务层与定向已覆盖。
6. **C23 性能与 C24 正式包放行不代签**：本轮未跑整机性能矩阵与 C24 发布门禁。

## 代码落点

- 服务：`src/backup/{format,schema,inspect,gate,switch,flow}.rs`、`src/composition_asset.rs`、
  `Archive::consistent_snapshot_into` / `switch_locked`、`EditorService` 备份／恢复编排、
  `EditLedger::publish_relocation`、`LutLibrary::publish_rebind_object`、`ServiceError::Backup`。
- 桌面：`production/backup.rs` 五命令 + 启动裁决；`production.rs::workspace_dir` 与 boot hint；
  `lib.rs` 命令注册与启动接库前的恢复裁决；前端 `backup_controller.js` + `production.html/js`
  对话框与入口。
- 测试夹具：`src/bin/backup_child.rs`（崩溃脚手架）。未提交、未归档，按工作流待审阅。
