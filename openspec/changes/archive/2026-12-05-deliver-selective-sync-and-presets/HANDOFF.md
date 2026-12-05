# C10 交接（HANDOFF）

日期：2026-12-05。C10 已归档；这一页给 **C11／UI02** 接手。判据与未测状态以
[implementation/verification.md](implementation/verification.md) 为准，不因归档改判。

## 1. 交付了什么

- **共享补丁契约** `lumicraft_service::patch`：只投影 `C05_KEYS` 的已确认全局参数，
  `Set(值)` 与 `UseDefault` 分开，独立 `format_version = 1`；应用时按目标源类型与有效尺寸
  归一化，内容身份相同的写入判为无变化。同步与预设只走这一个入口。
- **本机预设** `Archive` v1→v2 事务迁移 + `preset` 表：稳定 ID、名称、补丁版本与内容；
  坏行按条标不可用，不封照片存档；列表按创建顺序。预设不写照片修订。
- **组图同步** `lumicraft_service::sync`：先接纳并占用目标，再只读准备、提交前原片复核、
  事务内精确旧修订落档；不激活目标、不挂当前 `SaveQueue`。单批串行、可停止、逐项回执。
  与 `open`／`open_group`／`activate_photo`／`request_leave`／`close_archive` 共用接纳门。
- **试用分离** `lumicraft_service::trial`：候选只进预览，意图号单调、令牌一次性消费；
  切图、离页、切工具、对比与普通编辑都作废候选，导出仍绑确认快照。
- **桌面入口**：照片栏「同步…」打开共用项选择器；右栏「风格 · 我的预设」短列表，
  支持命名保存、试用、换项、取消和应用。增量规范并入
  [sync-and-presets](../../../specs/sync-and-presets/spec.md)。

## 2. 给 C11／UI02 的接口与边界

| 项 | 契约 |
| --- | --- |
| 项选择器 | `prod_preset_candidates` 返回 C05 稳定 key、中文标签、当前已确认值与规格默认值；`c10_ui.js::createItemSelection` 默认全不勾，圆盘两轴是独立 key。UI02 的预设面板继续复用，不另抄一份值域。 |
| 预设记录 | `prod_preset_save({name, keys, activation, editContext})` 返回稳定 ID；`prod_preset_list` 返回 `{id,name,usable,reason}`，坏项保留但禁用；`prod_preset_trial`／`_cancel`／`prod_preset_apply`／`_invalidate` 控制试用。服务侧 `Archive::load_preset(id)`。 |
| 同步批次 | `prod_sync_begin(SyncRequest)` 接纳并立即在后台工作位运行；`prod_sync_status(id)` 在占用释放后仍可读终态；`prod_sync_stop(id)` 只停剩余。结果种类 `saved`／`unchanged`／`skipped`／`failed`／`not_run`，不得以「跳过」冒充成功。 |
| 范围 | `SyncRequest` 自带 `workspaceId`、源 `photoId`、`activationId`、`editContext`、确认修订、目标 ID 与 key；服务按 C09 清单顺序去重并排除源，不读实时勾选。C11 批量导出的范围口径与此一致，但导出仍是独立能力。 |
| 试用 | 前端在发请求前分配递增 `intent`；服务按意图水位拒绝迟到命令。试用不产生修订、撤销项或保存任务；只有 `prod_preset_apply` 消费令牌后走单图确认。UI02 不得把试用候选写进草稿或导出快照。 |
| 存档版本 | `user_version = 2`；旧 v1 库事务性加表，未知版本仍拒绝。预设目录只在访问时读取，不在开图或渲染时加载。 |

## 3. 证据状态

- `pass`：C10-01～05 的 Rust 集成测试与单测、Node 5 条新用例；`./scripts/check.sh` 全绿；
  Release 构建成功；真 GUI 的组图勾选、同步对话框与结果回执通过。
- `pass`（人工实机）：预设的命名保存、短列表取用、试用、取消与应用，交付方在 Release 二进制上走通并确认无问题（2026-12-05）。
- `untested`：预设 GUI 的自动化脚本取证（AX 文本框输入未打通，原始记录保持 12/24）、
  真机有改动的同步写入复核、写屏障并发崩溃窗口、批量坏档隔离、原生选图面板、
  1000 目标极值。详见 verification.md。
- 构建位置：`target/release/lumicraft-desktop-proto`；启动仍支持
  `LUMICRAFT_AUTOOPEN`／`LUMICRAFT_AUTOWORKSPACE` 注入，走正式入口。

## 4. 已知限制

- 首版预设只有新建、读取、试用与应用，没有重命名、删除或管理面板；重名精确拒绝。
- 同步不是可恢复队列：停止后要重试需重新选择并确认；进程非正常终止只保留已提交项。
- 试用支持当前图，勾选的其它照片不跟随；预设不关联来源照片的后续修改。
- 本轮顺带修复 C04 遗留的 `SaveQueue::attach` 未重置 `confirmed`：换图后旧图的修订号
  会让新图被误判为有未落定写入，从而挡住切图。该修复有独立单测钉住。
