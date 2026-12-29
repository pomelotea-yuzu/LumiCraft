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

## 验证与归档

> 用户指示：首页仍在迭代、后续还有内容要加，验证走查与归档暂缓。

- [x] 8. 本机开发数据：把 Application Support 下损坏的旧 v13 档库挪到同级备份目录，开发模式确认启动检查通过。
  - 结果：`workspace` 与 `pre-upgrade` 已移至 `app.lumicraft.prototype.fix11-backup-20261228/`；dev 启动新建 `lumicraft.edits.sqlite3` 且无启动受阻横幅。
- [ ] 9. 开发模式实机走查：菜单中文标签与设置/退出通路、品牌与标语、三个入口进入后返回首页、最近工作卡片/就地菜单/文件夹封面/缩略图清晰度与加载；记录结果。
- [ ] 10. 收尾：合并能力规范、归档 Change 并更新索引，整合后统一运行一次 `./scripts/check.sh`。
