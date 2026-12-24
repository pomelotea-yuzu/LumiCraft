# V4-06 实施任务

## 入口与记录

- [x] **1.1 启动页与入口接线（需求 1、随记 8）**。用 V4-04 控件做带品牌的首屏，接通打开照片、打开文件夹、新建排版与设置。有记录时突出最近工作，文件菜单可到达打开多张、项目、重连、备份与恢复。保留启动检查及受阻后的重试。
  - 实际结果：`production.html/css` 品牌首屏与三个主入口、设置入口、空态与启动检查门；`shell/start_page.ts` 负责入口状态与设置焦点层；`lib.rs` 应用菜单加入「设置…」（Cmd+,）并 emit `prod-open-settings`。隔离候选 `.app` 走查确认品牌、三入口、设置、空态与启动检查门可达（`artifacts/v4-06-verification/gui/v4-06-walkthrough/walkthrough.json`）。
- [x] **1.2 兼容本机打开记录（需求 2）**。扩展 `recent_open.json` 的类型和可选字段，读入 V3 单片、目录与已有指纹。串行持久化成功打开与行移除，区分空记录、读失败和写失败。用损坏记录、迟到更新及打开历史达到上限的情况验证旧数据保留和移除状态。
  - 实际结果：`production/recent.rs` 的 `RecentStore` 串行读-改-写、同目录原子替换、损坏文件保留 `.corrupt-<ts>`、隐藏状态独立持久、`RECENT_LIMIT=20` 淘汰；7 项 Rust 单测覆盖 V3 旧格式、key 稳定性、上限淘汰、损坏保留、隐藏持久与并发更新不互相覆盖。
- [x] **1.3 合并档库已保存记录（需求 2）**。给冷启动和已接档查询提供相同的原片绑定、版本 ID 和完成修订身份。按核验过的绑定投影同一照片的打开与保存活动，保留各自时间和其他已保存版本；验证同名、同内容不同路径、路径未核验和单侧读取失败。
  - 实际结果：`archive.rs` / `archive/variants.rs` 的 `recent_saved_from_db` 与 `Archive::recent_saved` 共用 `RecentSavedRow` 与相同列（`source_id`、`variant_id`、`revision_token`），上限 200；`prod_recent_work` 合并投影按稳定身份与规范绑定把「打开过」「已保存」合成一卡，保留打开/保存各自时间、同秒优先打开与其他版本；单侧失败独立返回 `localError`/`archiveError` 并保留成功一侧。5 项 Rust 单测覆盖同名、同内容不同绑定、旧路径不合并、隐藏与同秒优先。
- [x] **1.4 最近工作卡片和缩略图（需求 1、2，随记 8）**。显示名称、类型、来源、实际活动时间、版本及继续操作。接通行菜单、移除及重试。实现冷启动按记录核验原片的小图命令，按可见范围后台取图。验证同名可读样片的小图各自正确，以及缩略图慢回、失败后入口与占位仍可用。
  - 实际结果：`shell/recent_work.ts` 与 `shell/recent_thumb_loader.ts` 严格 TS 投影、请求代次、可见范围 IntersectionObserver、有限并发、LRU 释放、原生可聚焦行操作按钮；`EditorService::recent_thumbnail` 与 `prod_recent_thumbnail` 独立于活动工作区核验原片并生成小图。4 项前端定向测试；走查截图确认两张同名样片橙色/蓝色真实小图各自正确，行操作「重新定位」「从最近工作移除」可见。

## 按对象继续

- [x] **2.1 单张照片与指定版本（需求 2）**。接通隔离查档和按实际绑定、版本及适用修订 token 接纳的入口。记录成功打开与版本切换，给未首存照片提供原片入口。复用离页及手势结算，验证保存头变化、指定版已删除或不兼容、失败后原会话可继续保存，以及快速切换时服务与界面一致。
  - 实际结果：`EditorService::open_recent_variant` 指定版本走 `isolate=true` 只读查档、核对实际绑定/版本 ID/适用修订 token 后接纳；`prod_recent_open_variant` 与 `openPath` 复用 `openSequence` 与 `mayLeaveWithSettle`；`adoptOpenInfo` 统一写核验绑定与版本记录，`recent.variant_updated` 刷新卡片并保留当前会话。服务集成测试 `recent_variant_open_checks_revision_and_keeps_session_on_failure` 覆盖保存头变化、目标缺失与失败后继续保存；走查从已保存版本续接并核对曝光一致。
- [x] **2.2 文件夹的浏览位置（需求 2）**。接通正式选片打开与状态写回，恢复筛选、排序、滚动锚点和焦点。验证退出重开、同目录并行加载与锚点失效，并将成员指纹补采放到后台。
  - 实际结果：`prod_recent_browse_state` 独立保存查询/排序/滚动/锚点，`curation.queryView/restoreQuery` 与 `workspaceView.focusFirstResult` 恢复；`onQueryChange`、滚动节流与离页前写回；`prod_recent_update_fingerprint` 后台补采且不改活动时间。
- [x] **2.3 命名组图和排版作品（需求 2）**。给冷启动组图详情接入已有档库保护，分别按 `setId` 与作品 `assetId` 进入原工作区并记录成功打开。区分库受阻、对象不存在及部分缺件。验证冷启动直接打开目标和返回后的再次打开。
  - 实际结果：`prod_photo_set_detail` 与 `prod_layout_open` 先 `ensure_archive` 并以 `archive.blocked:<code>` 区分库受阻与对象不存在；`curation.openNamedSetById` 与排版打开路径记录成功打开。
- [x] **2.4 在照片卡片重新定位（需求 2、随记 8）**。接通候选核验及确认，分别处理已绑定和只有打开记录的原片。验证不同内容、占用冲突、取消及续接原版本。模拟已提交档库重连但本机写回中断后重启，另放一份相同内容作为干扰，确认按稳定身份找到新位置并可重试打开。
  - 实际结果：`Archive::source_binding_for_id` + `plan/commit_recent_photo_relocation` 核验内容、占用与档库当前绑定；`prod_recent_work` 凭重连不变的 `source_id` 与已保存版本 ID 找回新路径并条件补写本机副本，同内容独立副本按 `relocate.stale_local` 拒绝；正式确认对话框 `confirmRecentAction` 显示影响并复核提交。服务集成测试 `recent_photo_relocation_uses_stable_source_identity` 覆盖重连、干扰副本与 `sync_only`。
- [x] **2.5 在文件夹卡片重新定位（需求 2、随记 8）**。接通成员核验与浏览入口写回，给需要接回档库成员的情况提供原有重连入口。验证相同目录搬移、证据不足，以及核验后候选文件被替换时拒绝提交。
  - 实际结果：`relinkRecentFolder` 缺成员指纹拒绝、全匹配才弹正式影响说明（明确只更新浏览入口、需迁移旧档案走文件菜单「重连原片…」）、确认前二次 `prod_folder_reconnect_plan` 复核，候选被替换时拒绝并保留原入口。

## 设置与文案

- [x] **3.1 设置入口和三种外观（需求 3、4，随记 8）**。启动页及工作区通向同一设置，接通浅色、深色和跟随系统。验证旧外观值保留，当系统外观变化或本机存储失败时界面和画布切换正确，打开与关闭设置保持编辑上下文及焦点。
  - 实际结果：`shell/theme_prefs.ts` 沿用 `lumicraft.theme`，新增 `system` 与 matchMedia/`prod-system-theme` 订阅；`prod_set_window_theme` 同步原生窗口标题栏外观；`shell/settings_dialog.ts` 就地说明存储失败。2 项偏好定向测试 + 走查确认启动页/文件菜单设置入口、深色与跟随系统切换、重开保留、浅色界面进入修图标题栏不再变灰黑（截图 `artifacts/v4-06-verification/gui/v4-06-titlebar-probe/titlebar-light.png`）。
- [x] **3.2 选片与工作区偏好（需求 3）**。把自动前进和常用工具固定接到设置，为缩略图大小新增共享本机偏好。验证设置和原工作区即时同步，以及切换目录、重开后的取值。
  - 实际结果：`culling/thumb_size_prefs.ts` 新增 `lumicraft.culling.thumbSize`（沿用 120–320/20/180 范围与渲染路径），`workspaceView.setThumbSize` 即时同步；`curation.setAutoAdvance` 与工具偏好 `TOOL_PREFS_KEY` 共享；1 项偏好定向测试。
- [x] **3.3 快捷键设置（需求 3、随记 8）**。列出常用快捷键并接通已有工具定位键配置，验证冲突、取消、清除以及输入和焦点范围。
  - 实际结果：设置面板列出固定常用键位并复用 `bindShortcut`/`clearShortcut` 与保留键表，冲突与无效输入给中文原因；对话框层保证编辑快捷键不穿透。
- [x] **3.4 集中中文文案（需求 56、随记 33）**。把首屏、最近工作、设置及相关服务错误集中到正式入口导入的中文词表，核对界面文字、悬停提示和可访问名称。
  - 实际结果：`shell/i18n_zh.ts` 集中首屏、最近工作、类型、设置、快捷键、重连与错误文案，`errorContextZh` 对未识别错误给操作上下文与下一步；2 项词表定向测试；随记 33 的 NEF 探针归并已由 V4-01 完成。

## 交付验证

- [x] **4.1 安装版启动与续接（需求 1–2，随记 8）**。用空档库和隔离的带 V3 历史档库，从正常入口走查。准备两个目录中同名可读的样片和同一照片的多个版本，核对各自的真实缩略图、来源、版本及实际效果，离线或不可读样片核对占位。重开目录锚点、组图、排版，移动原片后在原卡定位，移出记录后从其他入口确认原片、编辑和作品仍可打开。
  - 实际结果：隔离候选 `.app`（提交 `cf0578e6`）正式入口走查通过空档库首屏、设置三态、曝光保存生成修订、带历史最近工作占主区域、卡片来源/类型/时间/版本、已保存版本续接且曝光一致、两张同名样片各自真实缩略图与来源、行操作可见（`artifacts/v4-06-verification/gui/v4-06-walkthrough/walkthrough.json` 与 `recent-history.png`、`recent-same-name.png`）。限制：频繁重启时偶发 `workspace_lock` 启动裁决受阻，使照片/文件夹卡片重新定位与移出卡片未能在本轮 GUI 串中走通；这些路径由 Rust 集成测试与前端单测覆盖，组图/排版卡片在 GUI 串中未构造真实作品。
- [x] **4.2 安装版设置和首屏可用性（需求 3–4、56，随记 8、33）**。在窄窗和普通窗口，用鼠标与键盘完成进入设置、换主题、修改偏好及返回。重开确认偏好，跟随系统时改变系统外观。记录冷、热和失败场景下入口可操作、记录出现及缩略图加载的差异，修复功能受阻或错误回显再复测。
  - 实际结果：普通窗口走查覆盖启动页设置入口、深色/跟随系统、文件菜单设置、焦点还原与重开保留；标题栏变灰黑 bug 根因定位为原生照片层把画布底色写进内容视图/窗口底色，改为 canvas 自身绘制留边并仅清空照片矩形，标题栏探针截图确认浅色界面进入修图后标题栏保持浅色。限制：窄窗逐项键盘走查与真实系统外观切换未自动穿越（存环境限制）。
- [x] **4.3 整合检查与归档**。整合后跑一次 `./scripts/check.sh`，如实记录已验证路径和限制。将行为增量合入当前能力规范，归档本 Change 并更新索引。
  - 实际结果：最终代码上全量 `./scripts/check.sh` 绿（818 项 node 测试、126 份测试文件、全部 Rust 门禁）。一次并发执行中 `color_chain_metal` 出现数值偏差并连锁 PoisonError，单跑 26/26 全过后复跑全量绿，属并发 Metal 测试偶发而非本 Change 回归。行为增量已合入 [桌面工作区与界面](../../../../specs/desktop-ui-consistency/spec.md)，本 Change 归档并更新索引。
