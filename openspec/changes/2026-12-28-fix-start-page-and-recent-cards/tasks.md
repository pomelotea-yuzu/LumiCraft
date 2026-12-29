# FIX11 · 启动页、系统菜单与最近工作修复任务

本 Change 由用户指定直接实施，不做独立审阅。交付前由开发者从正常入口核对，整合后统一运行一次 `./scripts/check.sh`。

## 系统菜单与启动页

- [x] 1. 在 macOS 上按系统首选语言（中/英）构建本地化窗口菜单；保留「设置…」（⌘,）与「退出 LumiCraft」（⌘Q）既有事件，预定义项使用系统标准行为；补中英文案选择的单元测试。
  - 结果：`lib.rs` 自建菜单（`NSLocale::preferredLanguages` 首项 `zh` 用中文，其余英文，缺失回退中文）；`menu_labels_follow_preferred_language` 通过；dev 实屏菜单栏为「LumiCraft 文件 编辑 显示 窗口 帮助」。
- [x] 2. 更新启动页与顶栏品牌：两处 `LumiCraft` 大小写、应用图标品牌标记、标语「今天修哪一张？」（空态与有历史一致）；空白态按钮去省略号并移除设置按钮；齿轮图标重画为视口内居中。
  - 结果：两处品牌为应用图标（96px 数据 URI）+ `Lumi<span>Craft</span>`；标语同步到模板与 `i18n_zh.ts`；按钮改为「打开照片 / 打开文件夹 / 新建排版」；删除 `blank-settings`；齿轮重画为上下对称居中；词表测试通过；dev 实屏确认。
- [x] 3. 接通返回首页：顶栏品牌按钮与文件菜单「返回首页」；修图会话走既有离页守门，选片网格与排版面板分别收口后回启动页并刷新最近工作。
  - 结果：`#home-btn` 与 `#home-menu-item` 绑定 `goHome()`；`goHome` 经 `mayLeaveWithSettle("switch", resume)` 后执行 `resetToStartPage()`（撤下原生照片/EDR 层、关闭排版面板、清空会话/浏览/组图状态、`setBlank(true)` 刷新最近工作、焦点回「打开照片」）。
- [x] 11. 将 macOS 红黄绿窗口按钮嵌入正式顶栏，去掉单独的原生标题栏行；顶栏左侧避让，空白区域可拖动窗口。
  - 结果：`tauri.conf.json` 设 `titleBarStyle: "Overlay"`、`hiddenTitle: true`、`trafficLightPosition { x: 16, y: 28 }`；`#topbar` 加 `data-tauri-drag-region="deep"`，避让移到 `.tb-left` 内（64px，≤460px 为 67px）保持中间导航相对窗口居中；dev 窗口实屏确认为单行顶栏且三颗按钮与品牌/文件菜单对齐。
- [x] 12. 首页反馈修正：最近工作卡片悬停/聚焦/菜单高光改主题强调色；就地菜单卡片两个操作按钮并排；从最近工作打开并返回时并入原记录（旧路径记录核验后不新增重复卡片，已有 `source_id` 保留，同路径不同内容/来源不合并）。
  - 结果：`.recent-card:hover/:focus-visible/[data-menu="1"]` 边框用 `var(--accent)`；`makeMenuFace` 改为 `.recent-card-menu-actions` 横排（重定位、移除、✕）；`RecentStore::record_open` 增加同原片合并规则并补 3 项单测（18 项 recent 测试通过）；本机 `recent_open.json` 中已重复的旧路径条目已移除（原文件留 `.bak-*` 备份）。
- [x] 13. 文件夹卡片无封面状态：封面读取失败或没有可用成员时占位显示告警色的「文件夹图片不存在」（其余类型保留类型占位），不自动删除记录。
  - 结果：`recent_work.ts` 的 `markThumbUnavailable` 在文件夹缩略图加载失败或无封面时切换占位文案与 `data-missing="1"`；`i18n_zh.ts` 增加 `folderImageMissing`；`base.css` 加告警色样式；词表测试同步。
- [x] 14. 界面配色改低饱和莫兰迪暖调并加顶栏快捷主题切换按钮（后台任务入口之前）：浅/深两套底色与强调色为燕麦灰底 + 灰陶土强调，画布保持中性灰；按钮图标/提示随外观同步，复用 `theme.toggle()`。
  - 结果：`base.css`（两套主题变量与 `#theme-toggle` 图标切换）、`stage.css`（`--control-fill/--control-hover/--focus-ring`）、`culling.css`（画廊底色）更新；`shell_head.html` 新增 `#theme-toggle`；`theme_prefs.ts` 同步提示与可访问名称；`desktop_shell.js` 绑定切换。
- [x] 15. 反馈二：深色主题改回中性炭灰底配低饱和黄铜强调（不再整体棕调）；文件菜单收敛为文件/项目操作 + 设置入口，备份与恢复、本机模型、生成式处理移入设置「功能与数据」分区，移除文件菜单里的「切换暗色」。
  - 结果：`base.css`/`stage.css`/`culling.css` 深色变量回中性炭灰 + `#cfa97b`/`#d8b78d` 黄铜；`dialogs.html` 新增设置分区并保留 `backup-open`/`model-open`/`generative-open` id（原控制器绑定不变，对话框叠在设置之上）；`theme_prefs.ts` 移除旧 `#theme` 菜单文案同步。
- [x] 16. 反馈三：取消应用内「文件 ▾」按钮，文件与项目操作移入系统「文件」菜单（含 ⌘O 打开照片、⌘⇧O 打开文件夹），系统菜单命令转发到 `#file-commands` 隐藏命令按钮沿用原处理；同时去掉 `open-group` 的重复监听。
  - 结果：`lib.rs` 的「文件」子菜单新增 8 项与 `menu_command_target` 映射、`prod-menu-command` 事件（单测补齐）；`shell_head.html` 改为隐藏命令按钮；`desktop_workspace.js` 监听转发（自身隐藏的按钮不触发）；`desktop_shell.js` 移除文件下拉逻辑；`base.css`/`stage.css` 清理 `#file-menu` 样式。
- [x] 17. 反馈四：就地菜单卡片改为路径在上、操作按钮沉底（`margin-top: auto`）。
  - 结果：`makeMenuFace` 顺序改为路径/说明在前、操作行最后；`.recent-card-menu-actions` 增加 `margin-top: auto`；design/spec 同步。
- [x] 18. 设置改为独立页面（参考 Qoder）：左侧「← 返回应用」、搜索框与分组分类（外观/选片/快捷键/工作区/备份与恢复/本机模型/生成式处理/关于），右侧卡片式内容；搜索过滤分类并自动切换；新增关于页（版本、当前主题、支持格式、数据位置，版本与目录由 `prod_boot_hint` 提供）。
  - 结果：`dialogs.html` 重写设置页结构与全部原控件 id；`settings_dialog.ts` 新增分类切换、搜索过滤、关于渲染与 `invoke` 依赖；`start_page.ts` 改为 `settings-back` 关闭与当前分类初始焦点；`desktop_chrome.js` 传入 `invoke`；`base.css` 替换为独立页面样式；`prod_boot_hint` 增加 `version`/`dataDir`。
- [x] 19. 设置内容铺满右侧并充实：去掉面板 760px 上限；快捷键表补全常用键位；工作区新增「显示直方图」「直方图黑白端点」「历史记录默认展开」开关（复用 `lumicraft.workspace.v1` 并即时应用）；备份/模型/生成式页显示实时状态；外观/选片/关于补充说明行与应用标识。
  - 结果：`base.css` 去掉 `.settings-page-panel` 上限；`i18n_zh.ts` `shortcutRows` 扩为 10 行实际键位；`dialogs.html` 新增行与 `settings-*` 输出；`settings_dialog.ts` 新增工作区偏好读写与 `prod_auto_backup_status`/`prod_boot_status`/`prod_local_model_catalog` 状态渲染；`desktop_chrome.js` 与 `desktop_workspace.js` 传递 `readWorkspacePrefs`/`setWorkspacePref`。
- [x] 20. 反馈五：打标键自定义（`mark_keys.ts` + `setMarkKeys`，选片/快捷键共用并即时生效）；快捷键页「常用键位」改一行一个（打标 4 项可编辑、固定项只读、工具定位键同样一行一个）；生成式处理直接移入设置页（启停、OpenAI 密钥保存/移除、逐操作可用性、服务与计费），移除原弹窗。
  - 结果：新增 `src/culling/mark_keys.ts` 与 `tests/culling/mark_keys.test.js`、`culling_keys.test.js` 自定义键测试；`curation_workspace.js` 启动载入偏好；`dialogs.html` 重排选片/快捷键/生成式面板并删除 `generative-dialog`；`generative_prefs_controller.js` 改为监听 `lumicraft:settings-generative` 按需刷新；`settings_dialog.ts` 渲染可编辑打标键与工具定位键列表；`i18n_zh.ts` 移除已静态化的 `shortcutRows`。
- [x] 21. 修复修图画面上下白边与闪烁：Overlay 标题栏下原生照片层与 EDR 层不再叠加 `safeAreaInsets.top`；原生照片层以当前画布底色作宿主兜底，窗口缩放、面板收放、视图切换的透明间隙不露窗口白底；排版面板铺满主区并补不透明底色。
  - 结果：`photo_layer_bridge.m` 与 `edr_view_bridge.m` 去掉 `safe.top` 叠加（日志 `in=(0,107.5,910,607)` 换算后顶边同为 107.5pt，留边从「灰+白」变为上下对称 16.5pt 深灰）；`canvas_preview.js` 与 `desktop_workspace.js` 在 `prod_photo_present`/`prod_photo_claim` 传入 `--canvas-bg`，`lc_photo_set_window_background` 写入宿主视图底色（同宿主同色缓存）；`layout.css` 的 `#layout-panel` 加 `flex:1;min-width:0;background:var(--bg)`；逐帧截图核对面板收放、窗口缩放、100% 平移均无闪白帧；亮/暗主题与排版页走查正常；前端构建通过、1225 项 node 测试通过。EDR 层仅同步同一换算，未走查 HDR 场景。
- [x] 22. 修复点击原生菜单（如「默认方案」版本下拉）时画面反复闪成底色并显示「更新中」：显示环境签名只使用稳定屏幕/配置属性，不再包含动态 `currentHeadroom`。
  - 结果：复现时 `prod_display_environment` 日志显示 headroom 在点开下拉后 1.000→1.017→1.103→1.199→1.200 连续抬升，每次轮询都被判为显示环境变化，触发 `prod_photo_claim` 撤层、`presentationUpdating` 与重取帧；`edr_view.rs` 抽出 `display_signature`（屏幕/尺寸/缩放/潜在 headroom/色域，去掉 `current_headroom_milli`）并补单测，`color_status.ts` 的兜底签名同步去掉 `currentHeadroom` 并补断言（1225 项 node 测试通过）；修复后再点「默认方案」无 `photo_claim`/重取帧日志、逐帧截图 0 闪帧。HDR 查看仍由 `syncHdrViewPresentation` 独立轮询 headroom 调整呈现。
- [x] 23. 修复开图/另存后的状态失联与对照菜单失效：视口发布串行化并保持 `viewIntent` 跨激活单调；`adoptOpenInfo` 末尾预览失败不再作为开图失败回滚 `sourcePath`；另存版本等待末值结算并防重复提交；对照菜单点击恢复。
  - 结果：复现「首次编辑照片 → 另存版本」时抓到 `openPath:catch=service.stale.view_intent`：开图末尾取景与启动/布局刷新并发发布视口意图，后发先至被判 `stale.view_intent`，`openPath` 的 catch 把 `sourcePath` 回滚为 null，另存回执因缺路径跳过接纳；服务激活代次已推进而前端未更新，后续看原图/对照/专注查看重取帧全部报 `service.stale.activation`，版本下拉也不刷新。`canvas_preview.js` 的 `publishViewport` 改为 Promise 队列串行发布（合并重复视口），`adoptOpenInfo` 不再清零 `viewIntent` 并对末尾 `requestPreview()` 单独 catch；`version_workspace.js` 的 `saveVariantAs` 先 `beforeSwitch` 结算并加并发守卫；`desktop_shell.js` 对照菜单改为冒泡阶段收起且 `focusout` 仅在焦点移到实际元素时关闭（此前点击菜单项时焦点落回 body 会先关 `<details>` 导致 click 不派发）。实机验证（新开未入档照片 → 编辑保存 → 另存版本）：下拉立即出现并选中新版本、状态「已另存版本」、无错误；对照菜单两项可点击打开分割对照/并排比较，B/C/V 快捷键与关闭均正常。
- [x] 24. 修图头部操作整理：版本下拉菜单简化为直接的「另存版本…」按钮；另存弹窗统一为「另存版本」并修正名称标签竖排；「专注查看」「收起调整」改为文字按钮并分别回显「退出专注」「展开调整」；新增 B 看原图/看编辑后、C 分割对照、V 并排比较版本快捷键并列入设置快捷键页。
  - 结果：`develop_stage.html` 移除 `version-actions` `<details>`，`variant-save-as`/`variant-hdr-source`/`variant-sdr-base` 改为隐藏可控的直达按钮；`dialogs.html` 与 `export.css` 统一「另存版本」文案并让名称标签与输入框横排（卡片 400px）；`focus-toggle`/`panel-expand` 去图标改文字，`applyLayout` 同步文字与 `aria-label`，`stage.css` 清理对应图标规则；`desktop_workspace.js` 新增 B/C/V 全局快捷键（输入、弹层与选片网格不穿透；对照顶层时 V 可关闭并排比较，`dialog_layers.js` 暴露 `top`）；`comparison_controller.js` 文案统一为「版本」。实机验证：另存弹窗横排正常、另存后下拉含新版本；看原图、分割对照、并排比较按钮与快捷键均生效；专注查看隐藏面板与按钮并重取适窗，收起调整保留可「展开调整」且两者回显不同；1225 项 node 测试通过。
- [x] 25. 分割对照分界线拖动修复、并排对照 UI 整理与头部按钮图标化：修 `setSplitFractionFromX` 把 `fractionFromPointer` 数字展开成对象导致 `fraction` 永不更新的 bug，并阻止拖动时文本选择；重做并排对照布局与样式；修图头部操作改回图标按钮，「另存版本」去掉省略号。
  - 结果：`comparison_controller.js` 改为 `split = { ...split, fraction: fractionFromPointer(...) }`，`pointerdown` 加 `e.preventDefault()`，`base.css` 补 `-webkit-user-select: none`（输入框保持可选）；实机拖动分界线从 50% 移到 64% 且无选区蓝罩，合成画面正常。并排对照改为居中工具条卡片（左/右带标签下拉、换侧与关闭图标按钮、适窗）、两侧圆角面板（左/右标签 + 名称 + 用这侧续修）与深色画布底，菜单项带 C/V 键位提示。修图头部改为图标按钮（历史/看原图/对照下拉/专注查看/收起调整，按压缩放与 chevron 状态保留），`#compare` 与 `#focus-toggle` 不再覆盖可见文字，`#variant-save-as` 文案为「另存版本」。实机验证：图标头部、并排对照新样式、专注/面板图标切换与恢复均正常；1225 项 node 测试通过。
- [x] 26. 并排比较布局与显示整理：顶区改为与顶栏一致的浅色通栏工具条，左右两半等分直达窗口边缘（无外圈深灰留边与灰带）；版本并排按原始比例「适窗」完整显示整幅（不裁切，画布内允许留边），隐藏版本比较下无效的视图倍率按钮。
  - 结果：`comparison_controller.js` 版本并排 `variantSideFrameReq` 固定发 `mode:"fit"`（按成片整幅等比放入各侧画布，画布内画布色留边可接受）；`base.css` 将 `#variant-pair` 改为无外边距/零间隔（1px 分线）、`#compare-toolbar` 改浅色通栏（`justify-self: stretch`、`--surface` 底、底边框）、两侧面板去圆角与边框并保留左右标签/名称/续修按钮；双照片/直出比较仍显示适窗倍率按钮。实机按 V 打开并排比较确认：左/右等分铺满主区、顶部无深灰带、整幅照片等比完整显示；1225 项 node 测试通过。
- [x] 27. 分割对照工具条精简：去掉「对照」标题与原图/修改前切换按钮，居中只保留静态的「原图 ←→ 当前」标签，关闭改为圆形 X 图标按钮独立放在居中内容右侧；底部操作提示 5 秒后自动隐藏。
  - 结果：`develop_stage.html` 的 `#split-toolbar` 重排为 `.split-center`（内含 `#split-status` 静态文本「原图 ←→ 当前」）加 `.split-close` X 图标按钮；`base.css` 改为三列网格（中间胶囊真正居中、X 紧随其右，透明遮罩不挡画布点击），补 `#split-hint[hidden]`；`comparison_controller.js` 分割对照固定以 `base:"original"` 打开，移除基准切换按钮与旧按钮同步，`showSplitHint/hideSplitHint` 在首次打开或查看历史步骤时显示提示并于 5 秒后隐藏、关闭/重置清理定时器。实机验证：工具栏仅显示「原图 ←→ 当前」居中 + 右侧独立 X，提示约 5 秒后消失；1225 项 node 测试通过。
- [x] 28. 修复「曝光警示+色域警示开启后拖动曝光到负值，画面不能再继续调整」：确认新修订后保存落盘会另签版本令牌，前端在落盘前刷到的会话令牌在下一笔确认被判 `service.stale.revision_token`，随后进入「末值确认状态未明」永久阻塞；服务端为同一修订同时接受落盘前后的令牌，前端对服务侧明确拒绝的确认按拒绝收尾并撤销残留意图，预览侧把过期手势候选安静作废。
  - 结果：`ServiceState` 新增有界 `variant_token_aliases`（激活/换版清空），`publish_candidate_ticket` 发布新修订时记录当前会话令牌，`validate_confirm_locked` 除权威令牌外也接受同一修订的会话令牌（其它非法令牌仍拒绝）；`gesture_controller.ts` 的 `commitOnce` 在服务侧明确拒绝（`service.*`）且查询无结算时按 `rejected` 收尾并调用 `prod_gesture_cancel_intent` 清理残留意图；`production/preview.rs` 把完成时已被丢弃的票和 `Stale("gesture")` 候选登记映射为受控作废（`preview.superseded`）。新增 `confirm_after_save_turnover_accepts_pre_save_session_token`（fix10_confirm）与「2.2 服务侧明确拒绝」控制器测试；dev 实机开启双警示连续拖动曝光两次（-3.40 → -5.00 → -2.85，并复测令牌已推进后继续拖动）均确认落盘为 r7/r8/r9/r10/r11，无 `stale.revision_token`/`stale.gesture` 红字；1226 项 node 测试与相关服务集成测试通过。

## 最近工作与缩略图

- [x] 4. 简化最近工作卡片：封面、名称、类型与时间，整卡主操作（支持键盘），已保存版本折叠；「⋯」原地切换同尺寸菜单卡片（重新定位 / 从最近工作移除 / 完整路径），Esc 与外部点击返回。
  - 结果：`recent_work.ts` 卡片只剩封面（含类型角标与 ⋯）、名称、「类型 · 时间」；整卡点击/Enter/Space 走主操作；已保存版本折叠为「已保存 N 版 ▾」；菜单面绝对覆盖同尺寸，重定位/移除并排在上、路径与核验说明在下，Esc 与外部点击返回。
- [x] 5. 文件夹卡片显示封面照片：后端为最近工作卡片投影 `coverPath`/`coverSha256`（优先普通图，退化 RAW），前端按封面加载与缓存；无封面保留占位。
  - 结果：`RecentWorkCard` 增加 `coverPath`/`coverSha256`；文件夹取首个已核验成员（普通图优先、按相对路径稳定排序）；新增 2 项 Rust 单测通过；dev 实屏 person-samples 显示成员封面，缺件旧目录保留占位。
- [x] 6. 最近工作缩略图清晰度与速度：新增 512 最长边、macOS ImageIO 降采样与 JPEG 编码的最近工作小图入口，前端 Blob 类型同步；更新并新增单元测试。
  - 结果：`lumicraft-io` 新增 `recent_thumbnail_jpeg_from_verified`（512 最长边、质量 85；macOS 统一 ImageIO 降采样，非 macOS 回退 image crate）；服务 `recent_thumbnail` 改用该入口；前端 Blob 改为 `image/jpeg`；`recent_jpeg_thumbnail_is_bounded_and_jpeg` 通过。
- [x] 7. 恢复主窗口显示环境监听与轮询（`pollDisplayEnvironment` 与 `prod-display-change`），消除启动 `ReferenceError`。
  - 结果：`desktop_workspace.js` 补回主窗口 `prod-display-change` 监听与 `pollDisplayEnvironment`（含重入去重），dev 启动无 `ReferenceError`。
- [x] 34. 为「历史与保存点」加入快捷键 L，并在各按钮悬浮提示统一标注键位。
  - 结果：`desktop_workspace.js` 快捷键新增 `L`（`#history-open`）；`develop_stage.html` 的 `#variant-save-as`（S）、`#history-open`（L）、`#focus-toggle`（F）、`#panel-expand`（H）与既有 B/C/V 对照按钮 title 统一带 `（键）` 提示，`applyLayout` 动态切换后的 focus/panel 标题同步带键位且 `aria-label` 保持干净；`dialogs.html` 快捷键页补「历史与保存点 L」一行。实机 L 开关历史面板正常，9 项设置/历史测试通过。
- [x] 33. 为「另存版本」「专注查看」「收起调整」加入快捷键 S / F / H。
  - 结果：`desktop_workspace.js` 的画布快捷键沿用既有输入/弹层/网格隔离门，新增 `S`（点击 `#variant-save-as`）、`F`（`#focus-toggle`）、`H`（`#panel-expand`），与已有 B/C/V 及打标 1/2/X/D 不冲突；`dialogs.html` 快捷键页「常用键位」同步列出三项。实机 F/H 来回切换回显「退出专注」「展开调整」，S 打开「另存版本」弹窗；9 项设置/历史测试通过。
- [x] 32. 近期步骤行首改数字序号并收紧按钮布局。
  - 现象：历史步骤行左侧只露出两个或三个点，且「另建版本」按钮顶出行框。
  - 根因：`.history-row` 在 250px 窄栏内要放描述与三个按钮，`.history-label` 被挤到 20px 宽只露出描述开头的几个字符；当前行少一个按钮导致挤压程度不同，露出的字符数也不同。
  - 结果：`version_workspace.js` 行首改显示修订序号（悬浮提示与 `aria-label` 保留完整描述与步骤 ID）；`export.css` 适度收紧行间距（6px）与按钮内边距（0 8px，保持 24px 高/12px 字号），序号宽 20px，三个按钮完整落在行框内且留 6px 余量；实机核对 `1 查看 回到此步 另建版本` 排布均衡，10 项历史/版本工作区测试通过。
- [x] 31. 修复「回到此步」后画面空白并停在「更新中」（`service.stale.seq`）。
  - 根因：`adoptVariantReceipt()` 调用 `adoptOpenInfo()` 把前端 `state.seq` 清零，但 `prod_variant_receipt` / `prod_history_goto` 不重置服务侧 `PreviewGate.latest_seq`；此后预览请求从 seq=1 重发，全被判 `service.stale.seq`（实测 req=2/3/4 ≤ latest=4），画面再无新帧。
  - 结果：`desktop_workspace.js` 的 `adoptOpenInfo` 不再清零 `state.seq`，帧序号跨激活保持单调（服务在真正打开新源时归零 `latest_seq`，单调序号仍大于它）；实机连续两次「回到此步」并继续调曝光，画面与直方图即时恢复、无 `stale.seq`；前端 4 项预览/帧栅栏测试与 `cargo fmt --all -- --check` 通过。
- [x] 30. 修复历史步骤「查看」卡死与历史行黑色边框。
  - 现象：历史与保存点面板点「查看」后命令永久无响应；浅色主题下每个历史步骤行出现一圈近黑粗边框。
  - 根因：`compare_open_self` 在持有 `self.state` 锁的块内调用 `history_step_document`，后者经 `history_scope` 再加同一把非重入锁而自死锁；`export.css` 的 `.history-row` 用未定义的 `var(--border, #444)`，浅色主题下回退为深灰黑。
  - 结果：`compare_flow.rs` 把 `state` 锁收窄到读取会话快照，在锁外解析 `step:<id>` 与 `original`/`before` 基准；`export.css` 改用主题变量 `var(--line)`；新增回归测试 `v408_step_compare_opens_without_reentrant_state_lock`（7 项 variants 集成测试全过，clippy -D warnings 通过）。实机点击历史步骤「查看」即时打开「查看步骤 ←→ 当前」分割对照，历史行边框恢复浅色细线。
- [x] 29. 清理开发期悬空最近工作记录，并修复 macOS 上「从最近工作移除」写盘失败。
  - 现象：启动页三张 `photo5.jpg` / `photo2.jpg` / `photo.jpg` 显示「照片」占位，其原片指向已清理的 `/private/tmp/lc-repro/*`；通过就地菜单移除时状态栏报 `recent.write_failed`。
  - 根因：`RecentStore::store_locked` 写同目录临时文件成功，但 `std::fs::rename` 替换已有 `recent_open.json` 被 macOS 拒绝（`Operation not permitted (os error 1)`）。
  - 结果：先备份 `recent_open.json` 与 `lumicraft.edits.sqlite3` 到 `~/Library/Application Support/app.lumicraft.prototype.fix11-cleanup-20261229/`；`store_locked` 保留原子 rename 优先，失败时退化为原地覆盖并记录诊断，应用内移除三条悬空卡片成功（`hidden` 含 `photo:s2`/`photo:s3`/`photo:s4`，原片与编辑未删）；`cargo clippy -p lumicraft-desktop-proto --all-targets -- -D warnings` 与 17 项 `production::recent::tests` 通过。

- [x] 29. 底栏与平移抓手精简：移除缩放条「✋ 抓手」按钮与平移提示文字，`base.css` 左右分置「文件与色彩」与缩放工具条并把详情浮层移到画布左下，补回「文件与色彩」按钮边框底色；保留普通查看直接拖动与空格临时抓手。
  - 结果：`develop_stage.html`、`layout.css`、`base.css`、`desktop_workspace.js` 移除 `#hand-toggle` / `#pan-hint` 及仅按钮使用的 `state.tempHand`、`tempHandActive()` 与对应文案；`#view-toggle` 以 `flex: 1` + `#color-info-open { margin-right: auto; border-color: var(--line); background: var(--raised) }` 分置，`#color-info-panel` 改 `left: 12px`。定向前端测试 21/21 通过，dev 实屏确认。
- [x] 30. 工作图诊断体验与阈值：固定统计区高度，交互手势期间跳过诊断恢复快路，曝光警示改为接近裁切口径，图例按开关过滤。
  - 结果：`stage.css` 给 `#diag-stats` 固定 `min-height: 2.8em`（未勾选警示时隐藏避免留空）；`canvas_preview.js` 在 `state.gesture` 期间冻结 `diagRequested = null`，松手后的清晰帧自动补算；`diagnostics.rs` 新增 `WORK_HIGHLIGHT_CODE=0.99` / `WORK_SHADOW_CODE=0.01`，`classify_work` 用 `srgb_encode(hdr_luma)` 判定接近裁切，色域/重叠与导出目标口径不变；`diagnostics_view.ts::legendItems` 只列当前开关实际着色类别。同步更新 `sdr-color-display/spec.md`、`v412_diagnostics.rs`（含近裁切回归）与 `diagnostics_view.test.js`。`cargo clippy -p lumicraft-service --all-targets -- -D warnings`、`v412_diagnostics` 5 passed/1 ignored、定向 node 测试 21/21 与 15/15 与 5/5 通过，dev 实屏确认。
- [x] 31. 查找工具融合为面板搜索框：把「查找工具或参数 ⌘K」按钮与居中查找弹窗合并为面板顶部搜索框 + 就地结果下拉，固定/近期置顶，其余按面板分区分组，已调整/已停用改为右侧小徽章。
  - 结果：`develop_panel.html` 的 `#tool-find` 改为包 `#find-input` 并把 `#find-results` 挂在 `#panel` 下，`dialogs.html` 删除 `#find-dialog`；`tool_finder.js` 去掉顶层弹窗依赖，支持点击/聚焦/⌘K 展开、输入过滤、↑↓/回车定位、Esc 与点击外部收起，下拉按搜索框 `getBoundingClientRect` 对齐，⌘K 自动解除面板收起/专注；`panelSections` 按 `groupTitle`（无则「工具」）分组，`renderEntry` 用 `.find-label` + `.find-badge`（已调整/已停用/混合段范围/快捷键）替代「·」串联；`export.css`、`stage.css` 与 `tool_finder.test.js` 同步。定向测试 3/3 通过，dev 实屏确认。
- [x] 35. 按油 UI 只读评审调整首页、光色面板与设置页：统一说明字号与对比；首页品牌区压缩、主按钮成组、最近工作中轴居中与卡片「⋯」主题化；光色面板直方图复位改图标按钮、分组与参数行节奏放大、底部 dock 弱化；设置页开关随状态显示开启/关闭、打标键输入框强调色可编辑提示、空列表文案跨列、关于页不再显示内部 bundle 标识。
  - 结果：`develop_stage.html`（`.blank-open-group`）、`develop_panel.html`（`#histogram-reset-height` 文案改 `↺` 保留 id/title/aria-label）、`dialogs.html`（4 处 `.settings-check` 改 `check-on`/`check-off` 两段、关于页应用行只留 `LumiCraft` 与「产品名称。」）、`settings_dialog.ts`（打标键输入框补 `title` 提示）、`base.css`/`develop.css`/`stage.css`（字号、间距、`#recent-work-list` flex 居中与卡片 280px、`.recent-card-more` 主题表面、`.settings-help` 等 12–14px、参数行/图例/直方图注释、`#panel-dock` 透明次级入口、`.settings-shortcut-list > .settings-help` 跨列）；同步 `design.md`。前端构建通过（`build-frontend: ok`），全量 node 测试 1227/1227 通过；dev 实屏核对亮/暗首页、修图光色面板、设置外观/快捷键/工作区/关于页生效。
- [x] 36. 光色面板反馈三项：折叠面板（曲线/颜色混合/分级与黑白）改为可同时展开；移除底部重复的「曲线/混色」dock；参数行去掉单位后缀与单位预留列，数值改为常驻可编辑输入框（直接改值、回车/失焦确认、Esc 还原、越界标红不提交）。
  - 结果：`panel_projects.js` 状态由单 `active` 改为 `open` 列表（兼容旧版 `active` 读回），`projectOpenMap/activateProject/closeProject` 支持多项同开；`desktop_workspace.js` 重置布局清空 `open`、去掉 dock 初始化与 `openFold` 依赖；`tool_navigation.js` 移除 dock 显示切换与 dock 按钮绑定；`develop_panel.html` 删除 `#panel-dock`（含 `#dock-curve/#dock-mix`），`develop.css`/`stage.css` 删除 dock 样式；`param_row.ts` 与 `light_color_controls.js::sliderRow` 移除 `<output>`/单位节点与点击展开逻辑，改为常驻 `input.param-number`（`mousedown` 阻止默认光标落点并聚焦全选、`focus`/`click` 亦全选，`Enter`/`blur` 提交、`Esc` 还原、↑↓ 按步长、越界 `aria-invalid`+`title` 提示，`setValue`/拖杆同步跳过聚焦中的输入框）；`panel.js` 去掉 `outputs` map，`portrait_workspace.ts` 混合态改用数值框 `placeholder="混合"`；`develop.css`/`stage.css`/`layout.css`/`tasks_export.css` 参数行恢复四列（名称/滑杆/数值框/复位）并加数值框样式，`#panel-adjust` 为 64px·1fr·46px·22px；同步 `design.md` 与单测（`param_row`/`panel_number`/`panel`/`v416_float_unit`/`panel_projects`/`tool_navigation`/`portrait_workspace`/`portrait_gesture_settlement`）。前端构建通过、全量 node 测试 1228/1228 通过；dev 实屏验证：多项折叠同开、单个折叠收起不影响其余、dock 已移除；单击数值框直接输入 1.8 回车、单击输入 25 后失焦均替换旧值并保存；随后还原曝光 2.05 与色温 0。
- [x] 37. 修复点击曲线「明度」后调节全部回弹：新档首次写光色段缺少 `version: 1` 被服务端判 malformed（`service.fault.lightColor`），且首批补丁形状非法时 Tauri 未清理服务侧 pending 意图，后续手势全部被 `GestureOwned` 卡住。
  - 结果：`light_color_panel.js::normalizeSegment` 输出段默认补 `version: 1`（已有版本保留），所有派生补丁（明度曲线/分级/分色/黑白/组开关/重置）均携带版本；`production/edit.rs::prod_gesture_apply_intent` 在 `seq == 1` 且批次或 `to_patch` 非法时调用 `state.service.draft_cancel_intent(req.intent)` 清掉 pending 意图后再返回错误；`light_color_panel.test.js` 增加版本断言（全量 node 测试 1229/1229 通过），`cargo fmt --all -- --check` 与 `cargo clippy -p lumicraft-desktop-proto --all-targets -- -D warnings` 通过。dev 实屏验证：新会话切「明度」后在曲线图加点成功保存（输入 1647 / 输出 2563，已保存 r10），随后曝光数值编辑保存（r11）不再回弹阻塞。
- [x] 38. 恢复面板动作按钮外观：面板扁平化规则把曲线/颜色混合/分级与黑白的动作按钮与折叠「固定」按钮的边框底色抹掉，恢复可见按钮样式（边框 + 表面底 + hover/选中/禁用态）。
  - 结果：`develop.css` 调整 `.curve-actions/.mix-actions button` 为 26px 高/12px 字号并补 `.group-reset` 与 `.sampling-bar` 行内布局；`stage.css` 在面板扁平化规则之后为 `#panel :is(.curve-actions button, .mix-actions button, .group-reset, .sampling-bar button)` 恢复 `--line` 边框与 `--raised` 底色及 hover 态；`layout.css` 固定按钮改为 `#panel details.fold > summary .project-pin` 22px 高可见按钮并保留已固定强调态；`light_color_controls.js` 黑白混色八色域显示名改为中文（红/橙/黄/绿/青/蓝/紫/洋红，权重内部键不变）。前端构建通过、全量 node 测试 1229/1229 通过；dev 实屏核对曲线操作、颜色混合、分级与黑白按钮及中文色域名生效。
- [x] 39. 修复「显影」页滑杆拖完回弹、无法调节：`raw_develop_controller.js` 的 `finishRawGesture`/`cancelRawGesture` 把未 `await` 的 Promise 当手势对象，提交时 `token` 为 `undefined`，后端报 `missing field token` 后回填旧值。
  - 结果：`finishRawGesture`/`cancelRawGesture` 先保存并 `await` 手势登记 Promise，再用解析后的 `{ session, gesture }` 令牌提交/取消；`raw_develop_controller.test.js` 新增拖动草稿→确认与 `pointercancel` 撤销两项回归（定向 10/10 通过）。dev 实屏验证：拖动亮度降噪 0→40 保存 r74、暗角提亮 0→29 保存 r75，状态栏显示「显影设置已更新」且无错误；复位回 0 后把 Test1 曝光恢复 2.05、高光恢复回到开启。
- [x] 40. 按油 UI 重整底部两条栏：照片带改为紧凑的当前照片切换器与分层动作，状态栏由日志行改为安静的保存状态 + 临时反馈。
  - 结果：`culling.html` 重排 `#workspace-bar`（来源标签 + `.strip-track` 包含前后翻页与照片带 + `.strip-actions` 分组，「浏览所在文件夹」收进「更多」详情菜单，「展开选图」补网格图标）；`culling.css` 条高 66→52px、背景 `--surface`、照片带卡片去边框改无框块（196px 宽、34px 缩略图、完整文件名保留扩展名、勾选框右置、隐藏星标与「当前」角标），「展开选图」为唯一 accent-soft 主按钮，「同步…」仅勾选后显示描边按钮；`workspace_view.js` 让「已勾选 N 张/清空/同步…」随勾选显隐与启停，并在点外部时收起「更多」。`shell_status.html` 把 `#save-chip` 改为按钮，`#save-detail` 与「另存副本…」收进 `#save-popover`；`desktop_workspace.js` 保存标签只留「已保存/保存中/未保存/保存失败」，修订号、最近保存时间、档库路径与另存副本进点击详情浮层（Esc/点外关闭）；短成功状态 4 秒自动消失，「已接回第 N 版编辑」/「首次编辑这张照片」5 秒后退场，警告常驻；常见服务错误码映射为可读中文并把原码放 `data-code`/title。前端构建通过、全量 node 测试 1231/1231 通过；dev 实屏核对亮/暗主题，验证勾选后计数与清空/同步启停、清空复位、「更多」菜单、展开选图、保存详情浮层（修订/时间/档库/另存副本…打开保存对话框）及 Esc/点外关闭生效。
- [x] 41. 修复 macOS 系统文件弹窗不跟随系统中文：点击「选片/打开文件夹」弹出的 NSOpenPanel 仍是英文。
  - 根因：系统面板语言按进程主 bundle 的本地化目录选择，不只看系统首选语言；发布包 `Info.plist` 缺少中文声明（`CFBundleDevelopmentRegion=English`、无 `CFBundleLocalizations`），开发模式直接运行裸二进制（`tauri dev`）没有 `.app` 也没有本地化目录，主 bundle 首选语言固定回退 `en`。
  - 结果：新增 `apps/desktop/src-tauri/Info.plist`（`CFBundleDevelopmentRegion=zh_CN`、`CFBundleLocalizations=[zh-Hans, en]`，由 Tauri 在打包与开发嵌入时合并）；`build.rs` 在可执行文件旁创建空 `zh-Hans.lproj`/`en.lproj` 目录，让裸二进制按系统首选语言选中文/英文。用最小 App/裸二进制对照实验确认机制后，dev 重开「打开文件夹」面板已显示中文侧栏与按钮（最近使用/个人收藏/位置/标签/取消/打开）；`cargo fmt --all -- --check` 与 clippy 通过。
- [x] 42. 优化选片打开 `datasets/person-samples` 的加载卡顿并修复 RAW 缩略图不显示。
  - 根因：macOS ImageIO 用内存数据打开索尼 ARW 时缺少 RAW UTI 提示，被误判成 `public.tiff` 而报 `io.decode.corrupt`（`ImageIO 未识别出任何图像项`/`缩略图建立失败`）；macOS 上普通大 JPEG 缩略图仍走 Rust `image` 全幅解码（单张约 7 秒），占满 2 个并发槽阻塞整页；服务层缩略图核验后又在 `ReadOnlyInput::from_digest` 重算第二遍 SHA-256；`createPhotoCard` 初始模型已带缩略图地址时未触发 `renderThumb`，前几张 RAF 卡空白。
  - 结果：`heic_apple.rs` 在 RAW 内嵌预览路径按 `probe(bytes).container.ciraw_uti()` 传入 `kCGImageSourceTypeIdentifierHint`（新增 `open_source_with_hint`）；`thumbnail.rs` 在 macOS 上所有格式统一走 ImageIO 原生降采样（RAW 仍只取嵌入预览，非 macOS 保持原路径）；`session_flow.rs::read_thumbnail_source` 改 `File::open` + `ReadOnlyInput::read_from` 单句柄单读单哈希并直接核对预期摘要；`Cargo.toml` 为 `sha2` 设置 dev 依赖 `opt-level=3`；`workspace_view.js` 缩略图并发 2→4；`photo_card.ts` 创建卡片后立即调用 `renderThumb()`。新增 `inputs_e2e` 的 RAW（RAF/ARW/CR3）缩略图 ignored 回归与 `photo_card.test.js` 初始缩略图/占位回归；定向测试（RAW 1/1、`fix10_thumbnail_sources` 2/2、thumbnail lib 2/2）、全量 node 测试 1232/1232、fmt 与 clippy 通过。dev 实测 person-samples 网格打开约 4.2s→0.6s，22 张可见缩略图单张 44–184ms，RAF/ARW/CR3/JPEG/PNG 全部出图。
- [x] 43. 修正选片网格点击行为，让鼠标选中与打标快捷键顺手衔接。
  - 现象：用户想单击照片先选中/聚焦再按 1/2/X/D 打标，但单击卡片会直接打开照片；只能纯键盘导航或点复选框。
  - 结果：`workspace_view.js` 网格卡片单击只聚焦卡片内打开按钮（保留焦点框，不打开照片），双击（`event.detail >= 2`）或聚焦后回车（键盘激活 `detail === 0`）才进入照片；照片带保持单击切换；顶部「查看大图/进入修图」沿用当前聚焦卡片。dev 实屏验证单击卡片留在网格并移动焦点、随后 1/2/X/D 作用于该卡片，回车/双击可打开有效 RAF/ARW 照片，复选框勾选与取消仍正常；全量 node 测试 1232/1232 通过。
- [x] 44. 按油 UI 走查建议优化选片网格五项：工具栏分层、卡片状态统一、筛选栏可折叠、失败原因落卡与卡片视觉减负。
  - 结果：① `culling.html` 顶部工具栏分为安静工具组（筛选开关/只看星标/排序/缩略图大小）与右侧动作组（「更多」菜单收比较所选、辅助选片、同步所选、导出所选、命名组图与已保存组图；「查看大图」次按钮、「进入修图」accent-soft 主按钮；「回到修图」仅从修图进入时显示并在纯浏览隐藏）；删除常驻 `#grid-compare-bar`，比较不足只在点击后经状态栏/提示条给出，打标条在未勾选时隐藏批量按钮、无撤回记录时隐藏撤回。② `photo_card.ts` 把打标胶囊统一移到照片区右下角（未标记也保留淡色胶囊，点按循环），去掉每卡重复「选片：」前缀与信息区分栏操作按钮，信息行固定最小高度；照片带保留信息行状态文字。③ 筛选栏缩至 152px，`#curation-toggle` 在所有宽度可用并支持桌面折叠/窄屏浮层，活跃筛选 chips 移到顶部工具栏，排序与命名组图移出左栏。④ 失败原因随 `markFailed(..., reason)` 与卡片模型下沉到对应卡片（打不开占位 + 原因 + 重试打开按钮），全局错误 `fail()` 支持 transient 自动退场（打开失败 6 秒后清除），成功切换照片清除错误；纯浏览选片状态栏以 `#browse-context`「选片：N 张照片」替换「已保存」。⑤ 网格卡片改为无框块（去描边与卡片白底，仅缩略图 4:3 圆角块承载明度差），统一缩略图比例与信息行基线，星标/勾选/打标胶囊浮在图上，缩略图滑杆压缩为 68px 紧凑控件。同步更新 `photo_card.test.js`（新增失败卡片与原因回归）、`sample_consistency.test.js` 与 `workspace_ui.test.js`；前端构建通过、全量 node 测试 1233/1233 通过。dev 重启实屏复核并修正两处实机问题：① 网格卡片的 `.photo-card-media`/`.photo-open` 恢复 flex 纵向布局，避免按钮内 aspect-ratio 缩略图折叠为 0 高；② 纯浏览激活失败不再调用无会话的 `keepCurrentSession()`，避免 `service.session.none` 覆盖卡片失败提示；另让条件 chip 移除时同步搜索框/侧栏筛选按钮，比较不足只在顶部提示条显示一次。实屏确认：工具栏分组与「更多」菜单、筛选栏折叠后网格 5→6 列、条件 chip 与搜索框同步、点击卡片聚焦后 D/数字键与打标胶囊生效、触发 RAW 解码失败的卡片显示「RAW 解码失败 + 重试」且全局提示 6 秒后消失、纯浏览底部显示「选片：28 张照片」、从修图进网格显示「回到修图」并可返回。
- [x] 45. 修复竖拍 RAF 打不开（误报 `io.decode.raw_decode_failed`）：`02_vv百禧公园白裙_卡腰正.RAF` 实际可被 CIRAWFilter 正常解码，原因为探测与显影方向不一致。
  - 根因：`probe.rs` 的 RAF 分支写死 `meta: None`，没有读取内嵌 JPEG 预览 APP1 里的 EXIF 方向（该片为 8）；`apple.rs` 按方向 1 算出预期 6240×4160，而 CIRAWFilter 已按方向 8 输出 4160×6240，几何校验失败报 `raw_decode_failed`。方向 1 的 `01_花柒天桥阴天_卡正.RAF` 不受影响。
  - 结果：新增 `raf_embedded_meta` 按 RAF 头 0x54/0x58 的有界偏移读取内嵌 JPEG 预览元数据（校验 JPEG SOI、越界与 1 MiB 扫描上限，坏预览不猜方向），RAF 探测返回该 `TiffMeta`；新增 `probe.rs` 合成 RAF 方向 8 回归与 `inputs_e2e.rs` 真竖拍 RAF ignored 回归（验证 `probe` 方向 8、`inspect` 存储 6240×4160 / 有效 4160×6240）。`cargo fmt --all -- --check`、`cargo clippy -p lumicraft-io --all-targets -- -D warnings`、probe 单测 19 passed/4 ignored、真竖拍 RAF ignored 回归通过；dev 实屏双击 `02_vv...RAF` 成功进入修图并正向显示竖幅画面。
- [x] 46. 选片网格支持双指捏合缩放页面（改变每页照片数量与大小）：捏合放大照片变大、每行更少，捏合缩小照片变小、每页更多；同时兼容 Ctrl+滚轮。
  - 结果：`thumb_size_prefs.ts` 新增 `pinchThumbSize(base, scale)` 与 `wheelZoomThumbSize(base, zoomDelta)`，沿用 120–320 与步进 20 的边界（滚轮累积量按 ±40 截断）；`workspace_view.js` 抽出 `applyThumbSize` 统一更新网格 CSS 变量、滑杆读数与本机偏好，并给 `#grid-view` 绑定 `gesturestart/gesturechange/gestureend/gesturecancel`（WebKit 触控板捏合）与 `wheel`（仅 `ctrlKey`，220ms 累积窗口、手势期间及结束后 150ms 忽略以免与捏合事件双触发），`preventDefault` 阻止页面级缩放且不拦截普通双指滚动；`culling.html` 滑杆补充双指捏合提示。`thumb_size_prefs.test.js` 新增换算与边界回归；前端构建通过、全量 node 测试 1234/1234 通过；dev 实屏合成 Ctrl+滚轮 3 次缩略图 120→160（卡片 129×98→175×132）、反向回 120（129×98），再恢复 180 回到 5 列，普通滚动未受影响。

- [x] 47. 修复「比较所选」一张显示不出/加载很慢，并排查其余对照失败项。
  - 根因：① `#grid-compare` 同时被 `curation_panel.js` 与 `workspace_view.js` 绑定 click，一次点击触发两次 `enterMultiCompare`，第二次 `clearCompareFrames` 清掉在途表并重复发起请求；交互任务槽仅 1 个且等待超时 3 秒，第二格 `admit_task` 报 `task_wait` 显示「此格暂不可用」（09/04 这对实测出现）。② 比较帧 PNG 编码在 dev profile 下未优化 flate2/miniz_oxide，单帧 PNG 编码约 1.4s；大 JPEG 走 `image`/`zune-jpeg` 未优化，单帧 2–4s。③ 4 张 macOS 导出 JPEG（03/06/07/08 剑道服）带紧凑 v4 sRGB ICC（描述仅 "sRGB"、para 函数 3 TRC），未被识别为 sRGB 却与 EXIF ColorSpace=1 判冲突，报 `io.decode.unsupported_color`。
  - 结果：移除 `workspace_view.js` 重复的 compare 监听与 `onCompareSelected` 传参，仅保留 `curation_panel` 入口；`compare_browse_frame` 任务等待超时 3s→8s；`Cargo.toml` dev profile 为 `flate2`/`miniz_oxide`/`lumicraft-io`/`lumicraft-core`/`image`/`zune-jpeg`/`zune-core` 设置 `opt-level=3`；`icc.rs` 新增 `RgbProfile::is_srgb()` 数值等价判定（矩阵/wtpt/TRC 采样对比标准 sRGB），`declarations.rs::is_srgb_profile` 对描述不匹配时回退数值判定；比较格失败页脚显示「读取失败，可重试」。验证：全量 28 张样片 `compare_browse_frame` 均成功（含 4 张紧凑 ICC JPEG，不再报 unsupported_color）；另将对照帧渲染完成后提前归还交互工作位，并用 zlib level 1 无损 PNG 编码缩短编码等待；dev 实屏 09/04 两格 0.82s、03/06 两张 42MP JPEG 两格 1.55s 内全部加载完成（此前 3.53s），且不再出现「此格暂不可用」；`cargo fmt --all -- --check`、`cargo clippy -p lumicraft-io -p lumicraft-service --all-targets -- -D warnings`、icc/declarations 单测、`browse_compare`、紧凑 sRGB JPEG ignored 回归与全量 node 测试 1234/1234 通过。

- [x] 48. 按油 UI 重整「构图」工具页布局：按任务分区、动作分主次、状态回显清晰，不改裁剪/几何语义。
  - 结果：`develop_panel.html` 将 `#crop-controls` 重组为「取景」（比例、左转/右转/拉水平、水平/垂直翻转、角度）与「几何校正」（透视、长宽/缩放/位移、空白、自由液化入口）两区，底部独立成片区（取消 + 完成主按钮、重置构图/清除构图次级），「成片」尺寸与「检查成片」为独立检查行；全部原控件 id 保留。`stage.css` 新增 `.crop-panel` 样式：动作成组块按钮、统一 28px 选择器与 26px 参数行、默认值不在起点时滑杆静止无已调整色、底部动作区 sticky 以在短窗保持主操作可见；`desktop_workspace.js` 让「拉水平」「检查成片」回显 `aria-pressed` 与高亮/提示行，几何回执到达时即时刷新成片尺寸（修复原来滞后一次操作），构图变更后刷新滑杆已调整态，`#crop-size` 只输出 `宽 × 高`。验证：前端构建通过（417 正式文件）、全量 node 测试 1234/1234 通过；dev 实屏核对亮/暗主题下的分区布局、比例/空白选择器、旋转/翻转/拉水平（含激活提示与退出）、检查成片/返回改框、成片尺寸随旋转/重置即时更新、自由液化入口切换与返回。

- [x] 49. 按油 UI 统一显影、局部、人像、修复四个工具页的层级、动作块与参数行，不改各工具行为与状态机。
  - 结果：`develop_panel.html` 重排 `#raw-develop-box`（摘要块 + 基础显影 / 镜头与细节两组，显影滑杆显示可编辑数值框并把复位改为 ↺ 图标）与 `#develop-unavailable` 空态块；顶层工具页图例统一为 13px 强标题（选区 / 精修 / 修复工具 / RAW 显影），局部与蒙版笔刷行的数值顺序同步修正；全部原控件 id、controller 选择器（`.develop-row`/`.develop-num`/`.develop-reset`/`.develop-limit`）保留。`tasks_export.css` 追加工具页样式：上下文条改为 13px 标题 + 胶囊状态 + 12px 说明的贴顶块；显式动作恢复为软块按钮并统一按下态；`#local-tools` 3 列、`#repair-tools` 4 列、`#pw-categories` 4 列工具选择块；人像范围采用/局部应用类主操作 accent-soft；选区/蒙版/修复列表、蒙版组成区与共享参数行统一节奏；范围滑杆行按「名称 + 滑杆 + 读数」对齐；显影页补足数字输入框样式。验证：前端构建通过（417 正式文件）、全量 node 测试 1234/1234 通过；dev 实屏核对亮/暗主题下显影 RAW/非 RAW 两态、局部工具块与蒙版参数、人像类别/范围/参数行、修复工具块/参数/操作行及自由液化入口返回。

- [x] 50. 补齐「风格」「图层」两页按油 UI 优化，使七个工具页（显影/构图/局部/人像/修复/风格/图层）视觉规则一致。
  - 结果：`develop_panel.html` 将图层图例改为「图层树」并标出添加工具条；`tasks_export.css` 追加风格页样式：入口三按钮成组（浏览风格主操作强调）、拖入区改软底块并成组导入、跳转行三列、放入参考图为整宽虚线块；胶片行与创意行统一为「标签 + 滑杆 + 读数/可编辑数值 + 复位 ↺」一行网格，LUT 组/参考匹配为软块，参数折叠收为安静入口，景深/动态模糊参数行沿用统一节奏；图层页添加图层三列成块、空态改软块、图层行/选中/拖放态、所选对象条、详细属性行与旧合成栈折叠均统一按钮/输入/层次。验证：前端构建通过（417 正式文件）、全量 node 测试 1234/1234 通过；dev 实屏核对风格页入口/拖入区/胶片/创意（含滚动到质感与光效、镜头虚化）、图层页空态与亮/暗主题。

- [x] 51. 构图页去杂乱：统一无框软块动作、理顺旋转/角度/翻转顺序并收拢自由液化入口。
  - 结果：`develop_panel.html` 去掉旋转/翻转按钮字形图标改为纯文字，把角度移到旋转按钮之后、翻转之前（与拉水平相邻），自由液化由独立灰底整行改为「几何校正」标题右侧的安静入口，拉水平提示缩短为单行；`stage.css` 将比例/空白选择器、旋转/翻转按钮、检查成片与取消统一为无边框软块（悬停/按下态一致），数值框保留下沉白底，移除「取景」上方多余分隔线、放大分区留白与行距。前端构建通过（417 正式文件）、全量 node 测试 1234/1234 通过；dev 实屏核对亮/暗主题与拉水平激活/退出，主操作仍完整可见。

## 验证与归档

> 用户指示：首页仍在迭代、后续还有内容要加，验证走查与归档暂缓。

- [x] 8. 本机开发数据：把 Application Support 下损坏的旧 v13 档库挪到同级备份目录，开发模式确认启动检查通过。
  - 结果：`workspace` 与 `pre-upgrade` 已移至 `app.lumicraft.prototype.fix11-backup-20261228/`；dev 启动新建 `lumicraft.edits.sqlite3` 且无启动受阻横幅。
- [ ] 9. 开发模式实机走查：菜单中文标签与设置/退出通路、品牌与标语、三个入口进入后返回首页、最近工作卡片/就地菜单/文件夹封面/缩略图清晰度与加载；记录结果。
- [ ] 10. 收尾：合并能力规范、归档 Change 并更新索引，整合后统一运行一次 `./scripts/check.sh`。
