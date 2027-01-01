# V4-21 · 交接说明

## 交付范围

按 `tasks.md` 1–17 逐项完成：设置入口与备份两类卡片；个人资源真实目录、预览/核验/同身份重连、具名水印接导出表单；服务端格式 2 分享派生预检与按预检身份发布；目标真实索引导入预检与确认导入；选片小图跨会话磁盘缓存；存储位置/分类占用/限额/换位置/清理；引用核对与隐藏；活动使用保护、退休账本与永久回收；持久偏好快照迁入/按组恢复默认值与导出默认值；完整备份按组偏好与清单偏好摘要；恢复预检偏好状态与独立应用/换选/重试；正式候选两份隔离档库实机走查与全量门禁。

## 关键口径与复用点

- 目录身份：`develop_key` 为成像身份核心，`external_refs` 不进 `develop_key`；模板变体 `variant_id` 只隔离任务/回执。
- 分享格式 2：`preview_key` 绑定行/授权/派生身份/分享名，发布只认该身份；载荷先临时文件原子发布、清单最后落盘；失败只清理本次创建的目录；内置风格走 `style_catalog::builtin_patch` 而不是 `preset` 表行。
- 导入预检 `ImportPrecheckV2` 必须 camelCase 序列化（前端按 `pendingDependencies` 消费）；所有带结构体参数的 Tauri 命令前端按 Tauri v2 约定把参数包在 `req` 键下。
- 使用保护 `resource_protection.rs` 为进程内有界账本，命中退休账本的身份拒绝新绑定；备份逐份核对 `manifest.json` 与载荷摘要，自足载荷不阻断、快照未复制/旧封装只留引用保守保留。
- 持久偏好 `user-prefs.json` 为白名单 8 键单份快照；取消候选持久化 `state=cancelled` 防同摘要重登记；`BundleManifest` 带 `preferencesBytes/preferencesDigest`，替换已发布偏好文件会阻止补回执。
- 实机候选构建注意：`tauri-codegen` 不把 `frontendDist` 文件列入 `rerun-if-changed`；更新前端后需让 `tauri.conf.json` 触发重跑并重新完整复制 `.app`（`cp -R` 到已存在目录会嵌套）。

## 验证与限制

- 全量 `./scripts/check.sh` 与候选实机结果见 `artifacts/v4-21-verification/走查结果.md`。
- 未做：DMG 只读映像（沙盒 `hdiutil` 受限）、原生文件/目录选择与模态中文输入受阻下的逐项 GUI（含私人署名模板 GUI 分享、同名异内容 LUT 先取消再确认、排版填图出片与旧保存点 GUI 出片）、Finder 拖放、定量 RSS/耗时；对应行为由服务集成测试与前端测试覆盖。
- 未 push、未打 tag、未改全局 git 配置。
