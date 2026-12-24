# V4-06 · 交接

## 交付与入口

- 启动页：`production.html` 品牌首屏 + 三个主入口 + 设置 + `#recent-work` 容器；`shell/start_page.ts` 管入口状态与设置对话框焦点层；全局应用菜单「设置…」（Cmd+,）emit `prod-open-settings`。
- 最近工作：`production/recent.rs`（`RecentStore` 串行仓库 + `prod_recent_work` 合并投影 + `prod_recent_thumbnail` + `prod_recent_browse_state` + `prod_recent_relocate_photo_plan/commit`）；前端 `shell/recent_work.ts`、`shell/recent_thumb_loader.ts`、`shell/i18n_zh.ts`。
- 续接：`EditorService::open_recent_variant`（隔离只读查档）、`Archive::source_binding_for_id`、`plan/commit_recent_photo_relocation`；`prod_recent_open_variant`、`prod_photo_set_detail` 与 `prod_layout_open` 的受保护接库。
- 设置：`shell/theme_prefs.ts`、`shell/settings_dialog.ts`、`culling/thumb_size_prefs.ts`；`prod_set_window_theme` 同步原生窗口外观。
- 候选安装版：`artifacts/v4-06-verification/installed/LumiCraft.app`（最终提交 `cf0578e6`，arm64 adhoc 签名）；走查证据在 `artifacts/v4-06-verification/gui/`。

## 关键口径与坑

- `RecentEntry::key()` 优先 `photo:s<source_id>`（重连不变），否则 `photo:<规范路径>|<sha256>`，只有路径的旧记录退化为 `path:<path>`；隐藏状态独立保存，不随打开历史 20 条上限淘汰。
- 首次打开尚无档库 `source_id` 时，本机 key 与合并卡片 key 不同；`prod_recent_work` 会把档库确认的 `source_id` 补回本机并归一路径（`/var` → `/private/var`），否则卡片上做移除/重连会判 `recent.entry_missing`。
- 本机首次打开若仍写一份未核验 `single` 记录，会与已核验照片记录拆成重复卡片；已统一由 `adoptOpenInfo` 写 `recordRecentWork`。
- `<details>`/`<summary>` 在 WebKit 下 AX 展开不可靠，卡片行操作改为原生可见按钮；重连确认用 `confirmRecentAction` 正式对话框层，不依赖 `window.confirm`。
- **标题栏变灰黑根因**：原生照片层进入修图首帧把 `--canvas-bg`（#363636）写进 `NSWindow.backgroundColor`/内容视图 layer，macOS 用它绘制标题栏。现改为 canvas 自身绘制留边、仅 `clearRect` 照片矩形露出原生照片层，窗口/内容视图底色保持透明；`prod_set_window_theme` 另外同步浅色/深色/跟随系统外观。
- 恢复 `recent_open.json` 损坏时保留 `.corrupt-<ts>` 副本并按 `recent.read_failed` 显示，不静默覆盖；档库与本机记录可独立失败，界面保留成功一侧并可重试。

## 验证与边界

- 最终代码上全量 `./scripts/check.sh` 绿（818 项 node 测试、126 份测试文件、全部 Rust 门禁）；13 项 Rust recent 单测、2 项服务集成测试、64 项 shell/node 定向测试通过。一次并发执行中 `color_chain_metal` 数值偏差并连锁 PoisonError，单跑 26/26 全过、复跑全量绿，属并发 Metal 测试偶发。
- 隔离候选 `.app` 正式入口走查：`artifacts/v4-06-verification/gui/v4-06-walkthrough/walkthrough.json` 覆盖空档库首屏、设置三态、重开偏好、曝光保存、已保存版本续接、两张同名样片真实小图与来源、行操作可见；标题栏探针 `artifacts/v4-06-verification/gui/v4-06-titlebar-probe/titlebar-light.png` 确认浅色界面进入修图后标题栏保持浅色。
- 未覆盖/限制：频繁重启时偶发 `workspace_lock` 启动裁决受阻，照片/文件夹卡片重新定位与移出卡片未在本轮 GUI 串中走通（由 Rust 与前端单测覆盖）；真实组图/排版卡片、窄窗键盘逐项走查、真实系统外观切换与系统断网未自动穿越；DMG 制作受本机沙箱 `hdiutil` 限制，交付为 `.app`。
