# FIX11 设计

## 系统菜单本地化

`apps/desktop/src-tauri/src/lib.rs` 不再沿用 `Menu::default` 的英文标签。macOS 上用 `tauri::menu` 自建菜单，语言由 `NSLocale` 首选语言列表首项决定：以 `zh` 开头用中文，其余用英文，读取失败回退中文（与界面其余文案一致）。桌面 crate 只对 macOS 增加 `objc2-foundation` 依赖（MIT/Apache-2.0，已在 Tauri 传递依赖树内），使用 `NSLocale::preferredLanguages`；非 macOS 保留 `Menu::default`。

| 菜单 | 条目 |
| --- | --- |
| 应用（LumiCraft） | 关于 LumiCraft、服务、隐藏 LumiCraft、隐藏其他、显示全部、设置…（⌘,）、退出 LumiCraft（⌘Q） |
| 文件 | 关闭窗口 |
| 编辑 | 撤销、重做、剪切、复制、粘贴、全选 |
| 显示 | 进入全屏幕 |
| 窗口 | 最小化、缩放、关闭窗口 |
| 帮助 | 空菜单，与默认菜单一致 |

中文与英文词条由一个纯函数提供并各有单元测试。预定义项继续使用系统标准行为与快捷键。「设置…」与「退出 LumiCraft」沿用 `lumicraft-settings`、`lumicraft-quit` 两个自定义 id 与现有事件处理。语言在启动时读取一次。

## 品牌区与启动页入口

- 顶栏与正中两处品牌名改为 `Lumi<span>Craft</span>`，保留现有的强调色分段样式。
- `.brand-mark` 不再渲染字符星号，改用应用图标缩小后的 96×96 PNG 内嵌数据 URI 作背景（不改动构建输入清单与静态资源校验）；顶栏 20px、正中 32px，圆角裁切与界面一致。
- 标语统一为「今天修哪一张？」：`develop_stage.html` 的初始文本与 `i18n_zh.ts` 的 `titleEmpty`/`titleHasRecent` 同步，空态与有最近工作一致；格式支持提示行不变。
- 空白态主按钮去掉省略号（打开照片、打开文件夹、新建排版），删除空白态「设置…」按钮；设置入口保留顶栏齿轮、文件菜单与系统菜单（⌘,）。`start_page.ts` 的绑定列表去掉 `blank-settings`。
- 顶栏设置齿轮重画为在 16×16 视口内上下左右对称留白的齿轮：原路径纵向占 1.8→16.0，叠加 1.5 描边后底部被裁约 0.75px，视觉上缺一两行。
- 窗口控制嵌入顶栏：`tauri.conf.json` 启用 `titleBarStyle: "Overlay"`、`hiddenTitle: true` 与 `trafficLightPosition`，去掉单独的原生标题栏行；避让加在顶栏左组（`.tb-left` 左内边距 64px，紧凑窗 67px），中间工作区导航仍按窗口居中；`#topbar` 加 `data-tauri-drag-region="deep"` 使顶栏空白可拖动、双击缩放，按钮等可交互元素照常拦截拖动。

## 返回首页

顶栏品牌改为可聚焦按钮 `#home-btn`（`title`/`aria-label` 为「返回首页」），文件菜单增加「返回首页」。`desktop_shell.js` 统一绑定回调，`desktop_workspace.js` 提供 `goHome()`：

- 有活动照片会话时先 `mayLeaveWithSettle("switch", resume)`，沿用末值结算与离页守门；被拒（保存中/失败需决策）留在原地。
- 排版面板打开时由 `closeLayoutPanel()` 收起。
- 撤下原生照片/EDR 层，重置会话、浏览与组图状态（`sourceId`、`workspaceExportId`、`currentPhotoId`、`variant` 等清空，`curation.reset()`，`workspaceState` 置空，`state.gridOpen=false`，`activationQueue.clear()` 且 `browseEpoch` 前进），`setBlank(true)` 显示启动页并刷新最近工作，焦点落到「打开照片」按钮。
- 已在空白态（无会话、无网格、无排版面板）时点击为无操作。

## 最近工作卡片与就地菜单卡片

卡片正常态：

- 封面（有封面来源时显示真实小图，失败或缺失保留类型占位）、封面左上类型角标、右上「⋯」更多操作按钮；
- 名称一行；元信息只留「类型 · 时间」；
- 有已保存版本时显示一行「已保存 N 版」折叠开关，展开后沿用原有版本行按钮按所选版本续接。

整张卡片可点击执行主操作（沿用 `primaryActionLabel` 与最近可核活动规则），并支持 Enter/Space；卡内按钮阻止冒泡。去掉卡片正文里的路径、独立主按钮和旧记录说明行。

「⋯」进入就地菜单卡片：同一张卡片在原位置以同尺寸覆盖显示操作面，上方显示完整路径（`displayPath`，可换行）与旧记录核验说明（如有），操作行沉底并排放置「重新定位」（photo/single/folder 可用）、「从最近工作移除」与关闭按钮。Esc、点击卡片外部或关闭按钮回到正常态；两个操作沿用原有处理与确认流程。卡片悬停、聚焦或菜单打开时用主题强调色边框标示当前卡片。

## 最近工作续接去重

从最近工作打开照片时，`RecentStore::record_open` 把指向同一原片的旧记录并入本次新记录并沿用其时间：同一路径、绑定不冲突且新记录身份不弱于旧记录时合并（旧记录只有路径或只有摘要时也算同一原片），合并时保留已有档库 `source_id`；同路径但内容摘要或来源不同（文件已被替换、同内容独立来源）则不合并，各自保留。被并入的旧键同时从隐藏列表移除。

## 配色与快捷主题切换

浅色界面（`base.css`、`stage.css` 控件填充、`culling.css` 画廊底色）为低饱和莫兰迪暖调：燕麦灰底、灰陶土强调色 `#c69a70`，危险/警示/成功为豆沙红、灰芥黄、雾绿；深色界面保持中性炭灰底（`#1b1b1b`/`#242424`/`#2d2d2d`）配低饱和黄铜强调 `#cfa97b`，不再整体偏棕。照片画布在两种外观下都保持中性深灰（`--canvas-bg`、画布文字与控件），避免有偏界面影响白平衡判断。顶栏在后台任务（`#task-open`）之前新增 `#theme-toggle` 图标按钮：浅色显示月亮、深色显示太阳，提示与可访问名称随生效外观在「切换暗色/切换亮色」间变化，点击调用 `theme.toggle()` 并沿用 `lumicraft.theme` 本机偏好与原生标题栏同步。

## 文件菜单精简与设置收纳

顶栏不再放应用内「文件 ▾」按钮，避免与 macOS 原生菜单栏重复；文件与项目操作统一进入系统「文件」菜单：返回首页、打开照片…（⌘O）、打开多张…、打开文件夹…（⌘⇧O）、打开项目…、保存为项目…、重连原片…、最近保存… 以及系统的关闭窗口。系统菜单项通过 `prod-menu-command` 事件转发给前端 `#file-commands` 里的同名隐藏命令按钮，沿用原有处理与可用性判断（自身隐藏的按钮如「保存为项目…」不触发）。应用菜单仍是「设置…」（⌘,）与「退出 LumiCraft」（⌘Q）。

「备份与恢复」「本机模型」「生成式处理」移入设置对话框新增的「功能与数据」分区，继续沿用原按钮 id（`backup-open`/`model-open`/`generative-open`），现有控制器绑定不变；这几个对话框从设置打开时叠在设置之上，关闭后回到设置。「切换暗色」由顶栏快捷按钮、设置外观与系统菜单承担。

## 独立设置页

设置从居中对话框改为覆盖窗口的独立页面（`#settings-dialog.settings-page`，仍由统一对话框层管理 Esc 与焦点循环）：左侧 236px 侧栏包含「← 返回应用」、搜索框与分组导航（偏好：外观/选片/快捷键/工作区；功能与数据：备份与恢复/本机模型/生成式处理；其他：关于 LumiCraft）；右侧为当前分类的卡片式列表（项目标题 + 说明 + 控件），卡片铺满主区右侧。搜索按分类标题与面板文本过滤分类并自动切到首个匹配项，无匹配时显示提示。原有控件 id 与偏好读写全部保留。内容补充：外观页说明菜单语言与快捷切换；选片页提供可编辑的打标快捷键；快捷键页的「常用键位」改为一行一个（打标 4 项可编辑，其余固定键位只读），工具定位键列表同样一行一个；工作区页新增「显示直方图」「直方图黑白端点」「历史记录默认展开」三个偏好开关（读写 `lumicraft.workspace.v1` 并即时应用）；备份与恢复页显示自动副本与启动检查状态；本机模型页显示能力就绪统计；关于页显示产品名称，并读取 `prod_boot_hint` 的 `version`/`dataDir` 显示版本与本机数据位置。

打标快捷键自定义：新增 `culling/mark_keys.ts`（偏好键 `lumicraft.culling.markKeys.v1`，四个动作各对应单个字母或数字，校验与去重回退默认 1/2/X/D）；`culling_keys.ts` 增加 `setMarkKeys` 应用当前映射，`curation_workspace` 启动时从本机偏好载入，设置页修改后即时生效；选片页与快捷键页共用同一份偏好并同步显示。

生成式处理直接进入设置页：原 `generative-dialog` 弹窗移入设置的「生成式处理」面板，沿用 `generative-status`/`generative-enabled`/`generative-key`/`generative-key-save`/`generative-key-remove`/`generative-ops`/`generative-info`/`generative-note` 等控件 id；控制器不再从 `generative-open` 打开弹窗，改为监听 `lumicraft:settings-generative` 事件在切到该分类时按需读取偏好（启动与开图仍不触碰凭据或网络），直接提供外部服务启停、OpenAI API 密钥保存/移除、逐操作可用性与服务计费说明。

文件夹封面由后端投影：`RecentWorkCard` 增加 `coverPath` 与 `coverSha256`。文件夹从 `members` 选封面成员，优先普通图像扩展名、其次 RAW，按相对路径稳定排序取第一个可用项；无成员则无封面。photo/single 的 `coverPath` 为 `primaryPath`、`coverSha256` 为 `sourceSha256`；set/layout 暂留空。前端缩略图加载与缓存身份使用 `coverPath`/`coverSha256`（回退 `primaryPath`/`sourceSha256`），photo/single/folder 有封面即按可见范围加载。文件夹封面读取失败或没有可用成员时，占位改为告警色的「文件夹图片不存在」；其余类型读取失败仍保留类型名占位，不自动删除记录。

## 缩略图清晰度与速度

`lumicraft-io` 新增最近工作缩略图入口：最长边 512（`RECENT_THUMBNAIL_MAX_EDGE`）。macOS 上所有支持格式统一走 ImageIO `CGImageSource` 缩略图（RAW 保持仅嵌入预览；其余使用 `CreateThumbnailFromImageAlways` 与方向变换），RGBA16 转 RGBA8 后编码 JPEG（质量 85），比 512 PNG 小一个数量级且编码更快。非 macOS 用 `image` crate 解码缩小后同样输出 512 内 JPEG，保持可移植测试。

既有 `thumbnail_png_from_verified`（256 PNG）及其余调用方（选片网格、组图、图层小图）保持不变。最近工作前端加载器 Blob 类型改为 `image/jpeg`；仍按代次/身份合并、限并发和 LRU 释放。仍按记录核对原片摘要（`expectedSha256`），不跳过校验。

## 回归修复与本机数据

- 恢复主窗口 `prod-display-change` 监听与 `pollDisplayEnvironment`（含重入去重）：读取 `prod_display_environment` 快照后调用 `refreshDisplayEnvironment({ snapshot })`，与现有生命周期调用点对齐。
- 本机 `~/Library/Application Support/app.lumicraft.prototype/workspace` 的 v13 旧档库挪到同级备份目录，应用启动时新建档库；不改迁移链与备份校验代码。

## 原生照片层对齐与画布底色兜底

Overlay 标题栏让 WKWebView 铺满窗口、网页 CSS 视口从 WebView 顶边开始（网页自绘顶栏），但 `safeAreaInsets.top` 仍报 32pt（标题栏重叠区）。`photo_layer_bridge.m` 与 `edr_view_bridge.m` 的坐标换算继续叠加 `safe.top`，原生照片层整层下移 32pt：顶部露出 32pt 白色窗口底、底部照片被画布留边裁掉 32pt，CPU 回退帧（网页画布正中绘制）与原生直出帧之间切换时会上下跳动，表现为闪烁。两个桥接都改为直接 `webTopInHost + y`，不再叠加 `safe.top`。

画布重建（窗口缩放、面板收放、窄/宽视图切换）会把 `#view-canvas` 清空；原生照片层模式下网页透明，透明间隙此前露出窗口默认白底，形成 1~2 帧闪白。`canvas_preview.js` 与 `desktop_workspace.js` 在 `prod_photo_present` / `prod_photo_claim` 中把当前 `--canvas-bg` 作为 `background` 传入，`lc_photo_set_window_background` 将宿主视图（WryWebViewParent）layer 底色设为该颜色（同宿主同色缓存，避免逐帧重建颜色）；Overlay 标题栏下顶栏由网页自绘不透明，不再有旧版标题栏染灰问题。画布与原生层之间的透明间隙显示画布底色，不再闪白。`layout.css` 给 `#layout-panel` 补 `flex: 1; min-width: 0; background: var(--bg)`，使排版面板铺满主区且不依赖窗口底色。

显示环境签名（推进显示代次的判据）此前包含 `currentHeadroom`（`screen.maximumExtendedDynamicRangeColorComponentValue`）。该值随系统 EDR 状态动态波动：点开「默认方案」这类原生 `<select>` 菜单时实测从 1.000 连续抬升到 1.200，每次 900ms 轮询都被判为显示环境变化 → `handleDisplayEnvironmentChanged` 撤下并隐藏原生照片层、标记「更新中」并重新取帧，画面连续闪成画布底色。`edr_view.rs` 抽出 `display_signature`，只取稳定的屏幕/尺寸/缩放/潜在 headroom/色域（去掉 `current_headroom_milli`）；`color_status.ts` 的兜底签名同步去掉 `currentHeadroom`。当前 headroom 仍随快照返回用于状态显示；HDR 查看由 `syncHdrViewPresentation` 独立轮询能力与 headroom 调整呈现，不依赖显示代次推进。

## 开图接纳、另存版本与头部操作

开图末尾的取景预览与启动/布局刷新可能并发调用 `publishViewport`。此前两笔 `prod_viewport_publish` 并发发送，意图号后发先至会被服务判成 `service.stale.view_intent`；该拒绝从 `adoptOpenInfo` 末尾的 `await requestPreview()` 抛出，被 `openFlow.openPath` 的 catch 当成开图失败：把 `sourcePath` 回滚为进入前的路径（新开未入档照片时即 null），随后另存版本的 `adoptVariantReceipt` 因缺路径直接返回，服务端已推进激活代次而前端停留在旧版本/旧激活，之后看原图、对照、专注查看/收起调整重取帧全部失败并报 `service.stale.activation`，版本下拉也不刷新。修复：`publishViewport` 用 Promise 队列串行发布并合并重复视口；`viewIntent` 跨激活保持单调不清零；`adoptOpenInfo` 末尾预览单独 catch，不让预览瞬时错误推翻已完成的接纳；`saveVariantAs` 先 `beforeSwitch` 结算末值并加并发守卫。

头部操作整理：版本菜单只有一个常驻项「另存版本」，故移除 `#version-actions` `<details>`，改为 `#variant-bar` 内直达按钮「另存版本」（无省略号；`#variant-hdr-source` / `#variant-sdr-base` 仍按 HDR 源显隐为隐藏按钮）；另存弹窗标题与状态文案统一为「版本」，名称标签与输入框横排。对照下拉（`#variant-actions`）点击失效的原因是 `focusout` 在点击菜单项时收到 `relatedTarget=null` 并提前关闭 `<details>`，按钮被撤出渲染树后 click 不派发；改为仅在焦点移到实际外部元素时收起，并在冒泡阶段关闭菜单。修图头部操作统一为图标按钮（历史、看原图、对照下拉、专注查看、收起调整，保留按下高亮、图标状态与 `title`/`aria-label`），`#compare` 与 `#focus-toggle` 的状态回显不再覆盖图标；对照菜单项附 C/V 键位提示。新增编辑器快捷键：`B` 看原图/看编辑后、`C` 分割对照、`V` 并排比较版本（输入框、弹层与选片网格不穿透；`dialog_layers` 暴露 `top` 供并排比较顶层时用 V 关闭），设置快捷键页同步列出。

分割对照拖动失效的根因是 `setSplitFractionFromX` 写成 `split = { ...split, ...fractionFromPointer(...) }`——`fractionFromPointer` 返回数字，展开数字不会写入 `fraction`，拖动只重组合同一比例。改为显式写回 `fraction` 字段；`pointerdown` 调用 `preventDefault()` 并给 `body` 补 `-webkit-user-select: none`（输入框保持可选），避免拖动时产生选区蓝罩。分割对照工具条精简为居中的静态「原图 ←→ 当前」标签（固定以原图为基准）与右侧独立的圆形 X 关闭按钮；底部操作提示显示 5 秒后自动隐藏，关闭/重置清理定时器。并排比较采用浅色通栏工具条（居中左/右选择带标签、换侧与关闭为图标按钮）与左右等分无外边距分栏（1px 分线、两侧面板保留左右标签/版本名/用这侧续修）；版本并排按原始比例适窗完整显示整幅、不裁切（画布内允许留边），该模式下隐藏无效的倍率切换按钮（双照片/直出比较仍保留适窗/100%）。

## 连续调整卡死与确认令牌推进

手势确认产出新修订后，`publish_candidate_ticket` 立即签发保存票并入队；档库保存线程完成时才为该修订生成新的 `revision_token`，而保存未落盘时 `variant_info()` 回退返回会话身份令牌（即上一修订的令牌）。前端在确认后立刻刷新版本身份，若刷在落盘前，就会把「修订 N + 旧会话令牌」记入 `state.variant`；保存完成令牌推进后，下一笔手势确认把该旧令牌作为基线令牌发回，`validate_confirm_locked` 与当前权威令牌比对失败报 `service.stale.revision_token`。该失败被手势控制器按「未明结算」处理，`uncertainGate` 永久阻塞后续输入，表现为「画面不能再调整」；其后的拖动还会以未登记的意图发预览请求，进一步显示 `service.stale.gesture`。

修复分三层：`ServiceState` 新增有界 `variant_token_aliases`（激活/换版清空），`publish_candidate_ticket` 为刚确认的修订记下当时的会话令牌；`validate_confirm_locked` 除权威令牌外，也接受同一修订的会话令牌（其它非法令牌仍拒绝，档库头仍用权威令牌核对）。`gesture_controller.ts` 的 `commitOnce` 在 `prod_gesture_commit_intent` 抛出 `service.*` 明确拒绝且按原身份查无结算时，按 `rejected` 收尾并调用 `prod_gesture_cancel_intent` 清理账本里残留的活跃意图，不再让未明闸门永久锁死；传输类错误仍走未明核对。`production/preview.rs` 对手势确认/取消后才完成的票（`Discarded`）和 `Stale("gesture")` 候选登记统一返回 `preview.superseded`，让过期候选安静作废，不再显示 `service.fault.frame_not_accepted` 红字。

## 油 UI 走查：首页、光色面板与设置页细化

首页：压缩品牌区与首屏节奏（`#blank` 内边距 20px、间距 12px；正中标记 32px、品牌名与标语字号收小一档），空白态次级文字提到 12px 并改用 `--text-2`；「打开照片」「打开文件夹」包入 `.blank-open-group` 成组，「新建排版」以 12px 间距分开，主按钮字号 13px。最近工作标题与卡片行改为居中：标题行 `justify-content: center`，卡片行用 flex 换行居中，单卡固定 280px 宽（满 3 张仍与 860px 容器等宽），卡片名称 13px、元信息/版本开关/菜单行 12px；「⋯」按钮从半透明黑底改为主题表面色 + 1px 线 + 6px 圆角。

光色面板：直方图头部只保留「直方图」「黑白端点」两个勾选开关，「默认高度」改为最右侧 `↺` 图标按钮（保留 `#histogram-reset-height` 原 id、`title` 与 `aria-label`）；轴标与注释提到 12px 并使用 `--text-2`；分组图例 13px、组间距 12px、参数行最小高 28px、标签 13px、读数 12px，混合面板同档；诊断行标签 13px、取色按钮 12px。参数行不再显示单位后缀（去掉 EV/%/° 单位列与单位占位），数值改为常驻可编辑输入框（`.param-number`，右对齐等宽数字，`mousedown` 阻止默认光标落点并聚焦全选，点击后直接输入即替换旧值，回车/失焦确认、Esc 还原、越界就地标红不提交），基础光调与分级/黑白滑杆行统一该形态；底部重复的驻留 dock「曲线 / 混色」移除，折叠标题成为唯一入口。右栏折叠项目（曲线、颜色混合、分级与黑白、HDR 高光）改为可同时展开（项目状态记录 `open` 列表，固定项仍靠前并保持展开），点击某一折叠仅切换自身。

设置页：说明文字 12px 并用 `--text-2`，项目标题 14px、分类标题 12px、导航项 13px（高 32px）、搜索框 13px、快捷键行 13px（键位 12px）、关于页路径 12px；工作区/选片勾选项改为随选中状态显示「开启 / 关闭」（`.check-on`/`.check-off` 由 `:checked` 切换）；快捷键与选片页的可编辑打标键输入框 40×24 并用强调色边框标示，`title` 提示「点击修改」；列表空文案跨满网格列；关于页「应用」只显示 `LumiCraft` 与「产品名称。」。

光色段版本与首批非法补丁：`light_color_panel.js` 的 `normalizeSegment` 为新构造的光色段补 `version: 1`（保留已有版本），避免新档首次写明度曲线/分级/黑白时因缺少 `LightColorSegment.version` 被服务端判为 malformed（页面报 `service.fault.lightColor`）；`prod_gesture_apply_intent` 在 `seq == 1` 的批次/补丁形状非法时调用 `draft_cancel_intent` 清理服务侧 pending 意图，避免后续手势一直被 `GestureOwned` 挡住而全部回弹。

## 验证

- 定向测试：Rust 单测覆盖中英文菜单词条选择、文件夹封面选择、512 JPEG 最近工作缩略图；node 测试更新词表断言。
- 开发模式实机走查：启动检查通过；系统菜单中文标签与设置/退出事件；品牌、标语、三个入口无省略号、齿轮居中；修图/选片/排版分别返回首页；最近工作卡片、就地菜单卡片、文件夹封面、缩略图清晰度与加载；控制台无 `ReferenceError`。
- Change 收尾统一运行一次 `./scripts/check.sh`。
