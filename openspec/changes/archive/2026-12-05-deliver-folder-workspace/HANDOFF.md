# C09 交接（HANDOFF）

日期：2026-12-05。C09 已归档；这一页给 **C10／C11／UI03** 接手。判据与未测状态以
[implementation/verification.md](implementation/verification.md) 为准，不因归档改判。

## 1. 交付了什么

- `lumicraft-service::workspace`：临时清单、规范路径去重、自然序、1000 上限、浅层目录枚举、不跟随符号链接；`open_group`/`activate_photo` 走「准备→接纳」，准备阶段无写入、正式解码验证、预算拒绝可重试。
- 激活代次 `activation_id` 贯通手势令牌、预览、视口发布、编辑确认、导出对话框和前端迟到回执；A→B→A 不复用。内容身份只留给存档命中与导出前源重验。
- 桌面正式页接多文件／文件夹／单张三种入口、照片栏、上一张／下一张、网格勾选、有序选中读取与有界浏览小图；RAW 小图用文件名占位，不触发显影。
- 增量规范并入 [folder-workspace](../../../specs/folder-workspace/spec.md)。

## 2. 给 C10／C11 的接口与边界

| 项 | 契约 |
| --- | --- |
| 组标识 | `workspace.workspaceId`；组内条目 `photoId` 为 `wN-pM` 不透明 ID，换组重置，退出不持久化。 |
| 当前图 | `workspace.currentPhotoId`；服务侧 `EditorService::workspace_snapshot()`、`workspace_path(workspace_id, photo_id)`；路径不进前端协议。 |
| 有序勾选 | 前端纯函数 `selectedPhotoIds(workspaceState)`（[workspace_ui.js](../../../../apps/desktop/src/workspace_ui.js)）返回与卡片显示同序的 `photo_id` 数组；切图保留、换组重置。C10 按项同步按此顺序取目标，C11 批量导出也按此顺序。 |
| 会话令牌 | 前端 `state.activationId` / `sessionToken` 与 `prod_export.req.session` 都是 activation_id 字符串；不要再传内容摘要。`GestureToken.session` 同为 activation_id。 |
| 导出边界 | 仍是**单张**导出槽位；已接纳任务绑定接纳时的快照与原片，切图不重绑、不丢反馈。批量与按项同步由 C10/C11 另立能力，不修改这里的导出门。 |
| 缩略图 | `prod_workspace_thumbnail(workspaceId, photoId)` 返回二进制 PNG；RAW/缺图返回稳定码，前端用文件名占位。不写持久缓存，不参与编辑/存档/导出。 |

## 3. 证据状态

- `pass`：C09-01～05 的自动化与真 GUI 主路径；`./scripts/check.sh` 全绿，Release 构建成功。真机 13/14，见 `artifacts/c09-verification/gui/c09-main.json`。
- `untested`：预算极值下的可重试路径（只做了错误分类单测）、「`inspect` 成功但正式解码失败」子分支、原生面板多文件/目录逐项实测（AX 键盘不可达，走同入口的路径注入）、进程重开后的单图续编、网格锁定态下逐项尝试编辑控件。详见 verification.md。
- 构建位置：`target/release/lumicraft-desktop-proto`；启动用普通双击或 `LUMICRAFT_AUTOOPEN=<原片>`／`LUMICRAFT_AUTOWORKSPACE=<目录或多路径>`。自动化注入仍走正式 `prod_open`／`prod_workspace_open`。

## 4. 已知限制

- 组图不持久化：重开只有单图按原片续编；勾选、组清单、缩略图与视图态都不落盘。
- 单组上限 1000；超限整组拒绝，不静默截断。
- RAW 不生成浏览小图，统一占位；不为填栏显影整组。
- 平台解码器／IOSurface 私有分配不可归属，不计入 32/64 的驻留口径。
