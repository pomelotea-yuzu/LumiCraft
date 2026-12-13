# C29 · 本地备份与恢复 · 交接

**状态（2026-12-13）**：已归档。T01–T13 全部完成；`C29-01`／`C29-02` 通过（定向＋进程＋真 GUI），`C29-03` 服务层与定向通过、GUI 失联入口可见，组合 GUI 腿按边界未签。实现提交 `32614f3`（未 push）；全门禁绿。增量规范已并入 [nondestructive-workspace](../../../specs/nondestructive-workspace/spec.md)。不代签 C23/C24。

## 交付内容

- **一致备份**：`.lcbackup` v1（32 字节头 + `VACUUM INTO` 的 SQLite 一致快照含已提交 WAL + 32 字节 SHA-256），同目录唯一暂存、流式哈希、create_new 占位 + 原子无覆盖发布，拒绝应用数据目录内目标与超大负载。目标、空间、写出都有稳定码。
- **候选预检与一次性票**：从同一文件句柄流式拷入私有暂存，核整文件摘要与负载摘要（前者尾部校验、后者票与切换身份）；v10 结构白名单（新建／迁移两种 `photo_edit` 布局、拒视图／触发器／虚拟表／额外对象）；物化前先核字段实长与尺寸乘积预算，再核版本组合、当前方案／上次成员／对象引用等正向关系。预检只发票，确认只消费票指向的暂存，不重读用户路径。
- **写入门位与锁交接**：`WriteGate` 在确认头推进前 `admit`，持到入队结算；维护先 seal 再 drain，未结算或未解决失败不取快照／不切库。`Archive::switch_locked` 在同一 `workspace.lock` guard 下核 checkpoint busy=0、显式关 SQLite 连接，才交接档库目录做文件切换。
- **可回退切换**：准备／提交／完成／回退／待裁决状态表；旧副本与候选留存件、安装件各自独立 inode；阶段记录原子换名并同步父目录。启动在接库前统一裁决：提交可证则落实、只见准备则回退、记录损坏／I/O 无法裁决则阻写保全，绝不自动建空库。
- **桌面与入口**：五个 Tauri 命令 + 启动裁决；顶栏与空白态共用「备份与恢复…」对话框，固定整库覆盖影响文案，成功后退出重开。
- **失联接续**：LUT 重绑改为先验规范内容、向全新无覆盖路径发布并条件切索引（`v1` 指针与备份后 `v2` 对象共存不互删）；正式本机图层 provider 按确切方案 locator 定位、拒逃出根、有界读取、内容身份由样点重算；错件即时拒绝不改档，同内容走 `publish_relocation` 按方案头条件持久化定位。

## 验证

| 判据 | 结果 | 证据 |
| --- | --- | --- |
| C29-01 | pass（定向＋GUI） | `tests/c29_backup_restore.rs` 3/3：项目／两方案／预设／确认值备份→分叉→恢复→冷读回→再写；`artifacts/c29-verification/gui/run/result.json` 前段（空白入口、创建回执、确认面、冷开） |
| C29-02 | pass（定向＋进程） | `tests/c29_switch_crash.rs` 4/4（真子进程 abort：安装前回退、安装后回退、提交后读回候选、不可裁决阻写）；`backup/gate.rs`、`switch.rs` 单测；确认面文案与退出 GUI PASS |
| C29-03 | pass（服务／定向）＋ 部分（GUI） | `tests/c29_composition_asset.rs` 3/3、`c13_local_lut` 全通过；GUI 搬移目录后显示「重连原片…」入口。组合「失联时正式预览／出片失败」GUI 腿未跑，按边界 `untested` |
| 真 GUI 主串 | 14/14 PASS | 同一 Release bin `db2330b8…`，`artifacts/c29-verification/gui/c29_gui_main.py` |
| 全量门禁 | pass | `./scripts/check.sh` 全绿（fmt／clippy -D warnings／cargo test／217 node tests／洁净度） |

## 边界与未测（如实保留）

- GUI 夹具未造两方案与非中性确认值（确认面显示「方案 0 个」）；两方案／确认值／预设／文档完整往返由 `c29_backup_restore` 定向覆盖，像素级出片对照未在 GUI 重跑。
- C29-03「LUT 仍失联时受影响方案正式预览／出片明确失败、健康成员照常打开」的组合 GUI 腿未跑；既有 fail-closed 资源校验单测覆盖，未重演预览／出片整链。
- C19 私有图层右栏原生定位按钮未接入 `production.js`；本轮交付服务层正式 provider＋条件保存＋按层诊断，GUI 定位入口记为 `untested`。
- 进程中断是同一脚手架的 `abort()`/kill 阶段强杀，非真实掉电实测；不代签断电一致性。
- C23 整机性能矩阵与 C24 正式包放行不代签。

## 复跑

- 构建：`cargo build --release -p lumicraft-desktop-proto`，产物另存 `artifacts/c29-verification/bin/`，摘要见 `build-identity.json`。
- 真 GUI：隔离 `HOME` 启动 `gui/c29_gui_main.py`；原生面板不可达时用 `LUMICRAFT_C29_BACKUP_SAVE/OPEN` 预置路径，仍走正式服务命令。
- 证据本体在 `artifacts/c29-verification/`（本机产物，不入库）；判据→结果→证据路径见 [implementation/README.md](implementation/README.md)。
