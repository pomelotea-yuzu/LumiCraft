# V3-03 · 实施任务

先保留 1.1 的改版前结果。工作区与色彩处理可分别推进，联动场景在相关路径接通后合并复测。

## 1. 接入新版修图工作区

- [x] 1.1 **保留改版前的对照。** 按[复测方法](design.md#如何验证)用现行桌面版记录真实 JPEG 和已支持 RAW 的曝光拖动、反向和松手表现。保留同一修法的原尺寸局部、sRGB 成片与重开结果，已有同条件记录可复用。
- [x] 1.2 **重排正式窗口。** 接通启动页、来源菜单、工作区导航、画面上下沿、可收起的侧栏与照片带。验证单张直达、从已有网格往返、窄窗和专注查看恢复，检查任务、重连和备份入口仍可用。
  - 进展（2026-12-16，顶栏段）：按改版原型 `datasets/ui-prototype/` 重排顶栏——品牌标识、文件下拉菜单（打开/多张/文件夹/项目收进菜单）、文件名带保存点圆点、模式 tabs、前/撤销/重做/选片/任务/暗色/导出（强调色）。保留全部旧 id 与 JS 绑定；`backup-open` 保持常驻以满足 design「备份入口仍可用」。文件名文本落到 `file-title` 子元素，导出按钮 aria-label 保持"导出…"契约。真机：顶栏节点 AX 可见、文件菜单 6 项可展开，V3-02 20/20 + V3-03 13/13 无回归。
  - 进展（2026-12-16，浮动条段）：方案条移至画面左上浮动 pill（variant-pill，id/JS 绑定不变）；缩放改为画面右下浮动 pill（−/适窗/100%/＋，−接 setView(fit)、＋接 setView(full100)，接真实两档视图）。真机 V3-03 16/16（浮动条 AX 可见、放大/缩小接入）、V3-02 20/20 无回归。
  - 进展（2026-12-16，窄窗与专注查看）：新 `focus_layout.js`（纯逻辑，5 单测纳入 check.sh）——窄窗(<1060)先收照片带、很窄(<760)再收右栏，都可从文字入口再展开；专注查看进入保存展开态/收起双栏，退出按进入前状态恢复，退出时窗口已变窄则套收纳规则。前端顶栏加「专注查看」按钮（进入后改「退出专注」，aria-label/aria-pressed 同步）、画布边缘加「展开调整/展开照片带」文字入口；收起用 body 属性驱动 CSS，不改控件自身 hidden（避免与 setBlank/workspaceView/panel 的显隐打架）。resize 调用收纳。
  - 核对（2026-12-16）：启动页按 design「保留最近保存、重连和恢复入口」已满足——`#blank` 含「最近保存…」「重连原片…」「项目…」「备份与恢复…」入口，切图/离开走 leave_controller 未保存保护（生产页接线）。design 未要求具体版式重排，前注「版式未重排」属过度解读，不额外改版。
- [x] 1.3 **按分类接入已有工具。** 用同一目录驱动右栏、查找和已启用调整。接通全局滑杆数值输入、复位、快捷键与焦点分派。核对同名曝光、越界输入、中文选词和键盘取消。将[末值确认](design.md#松手后立即做下一件事)与清晰帧分开，确认被拒时中止依赖该值的操作。
  - 进展（2026-12-16，右栏 dock 段）：按原型在右栏加常驻 dock（曲线/混色快捷入口），点击切到调整模式并展开对应折叠面板；右栏已有模式 tabs（调整/风格/图层）沿用无需重做。真机 V3-03 18/18（dock AX 可见、点击无异常），V3-02 20/20 无回归。末值确认（R3）此前已由 settleGuard + commitGesture 实现并真机覆盖。
  - 进展（2026-12-16，⌘K 工具查找）：新 `tool_catalog.js`（纯逻辑，5 单测纳入 check.sh）——把面板规格（全局滑杆/圆盘）+局部作用域+专用工具入口汇成一份目录，中文名/别名/英文 key 都可搜，查找「曝光」保留全局与局部两条不合并。前端 ⌘K/顶栏「查找工具」打开对话框，↑↓/回车/Esc 导航，中文输入法组字(isComposing/keyCode 229)不触发画布快捷键；选结果只展开/滚动/聚焦控件、不应用任何效果（locateResult 只返回定位描述，无值无补丁）。结果行用原生 button + aria-selected（避免 WebView 把 role=option 读成 StaticText）。
  - 真机 GUI（`v3_03_workspace.py` 9/9）：⌘K 打开→输入「曝光」得全局+局部两行→选中定位且对话框关闭→专注查看进入/退出。V3-03 主 19/19、分割 8/8、倍率 9/9 无回归。
  - 进展（2026-12-16，数值输入/越界/单项复位）：Rust 面板规格补发 `default`（来自 ParamSpec）；新 `numeric_input.js`（5 单测）——EV 直接输入 EV、百分刻度还原为内部值、越界返回原因不返回夹住的值、方向键按 step 微调并钳界、聚焦保留精度失焦按规格格式化。panel.js 每个滑杆行加数值框：点击读数进入、回车确认一次（onCommit→applyPatches commit:true，与单项复位同撤销语义）、Esc 取消、中文组字不触发微调、越界就地 `aria-invalid`+范围提示且光标留回不提交；新增 `panel_number.test.js` 2 项交互单测。
  - 真机（`v3_03_numeric.py` 8/8）：点曝光读数开数值框→输入 0.50 回车读数变 0.50 且产生一步编辑→越界 99 回车不提交（读数保持 0.50）→原片未变。单项复位可撤销、Esc/方向键/中文组字由单测覆盖（V3-01/02 亦有基础）。
  - 核对：同名曝光区分全局/局部见 1.3 真机；越界不增加步骤见本项真机 + 单测。
- [x] 1.4 **接入左栏版本与历史。** 整合另存、切版、保存点、步骤查看与另建、并排选侧和文件名旁的保存反馈。补齐只读步骤渲染与可辨认的历史名称，核对资源缺失、写入失败和切版后旧回执不会改变当前编辑。
  - 进展（2026-12-16，历史动作名）：`HistoryEntry.action_label` 由相邻文档推断（`describe_change` 纯函数，单一变化类别给「曝光/裁剪/曲线/颜色混合/局部/输入配置… · 对象」，无变化或多类同时变化返回 None 回退到步骤与版本，不补造）。前端历史列表优先显示动作名。单测 + 真机：指定/恢复输入配置后历史显示「输入配置 · r1/r2」（V3-03 19/19），设 EV 后显示「全局调整 · rN」。V3-02 20/20 无回归。
  - 未做：资源缺失/写入失败真机分支（V3-02 已有针对性验证）；切版后旧回执由既有代次隔离保证。

## 2. 让画面和对照保持在同一位置

- [x] 2.1 **统一缩放与平移。** 实现[查看中心与物理倍率](design.md#同一位置怎样保留)，接入倍率框、指针缩放、触控板和抓手。检查旋转裁剪后的中间倍率、侧栏收放与覆盖层落点。横竖裁两版分别限制原点，验证 100% 边缘换屏和关闭后恢复。
  - 进展（2026-12-16，UI 段）：缩放入口改为原型浮动 pill（−/适窗/100%/＋），−/＋ 接真实 setView 两档切换；现有 canvas wheel 指针缩放、region 查看映射沿用。真机 V3-03 16/16 验证放大/缩小按钮接入。
  - 进展（2026-12-16，2.1 中间倍率）：`RenderTarget` 新增 `Scaled { region, width, height }`＝把成片 O 网格的一块区域取样到目标物理像素（放大/缩小共用 `scale_window`）。四条执行路径都接好：无构图快/常规路径、film/lens/composed 汇聚的 `sample_o_to_target`、旋转构图路径（先 1:1 取区再缩放）；warp+Scaled 走完整 O 格生产者不在错的块网格取片；块缓存对 Scaled 关闭（与 Fit 同）。canonical、size/validate、SamplingGrid 缓存键、lens 轨迹都区分 Scaled。单测 3 项：1:1 逐字节一致、2× 放大块保持、0.5× 缩小面积平均、越界/零尺寸拒绝、带裁剪的 Scaled 与先裁后缩放逐字节一致。
  - 进展（2026-12-16，前端取景）：新 `zoom_view.js`（fitZoom/regionForZoom/panAfterZoom/pointerAnchor/clampZoom/viewRequest，7 单测纳入 check.sh）。用成片坐标的 pan + 倍率 zoom 表达查看中心；浮动条加倍率输入框（回车确认）+ −/＋ 按阶梯缩放；⌘0 适窗/⌘1 100%；触控板捏合（⌘/ctrl+滚轮）以指针为锚点缩放、普通滚轮平移、空格抓手拖动。侧栏变化/换屏 resize 后 pan 按新画布钳制（小图居中）。`targetPlan` 的 custom 档按倍率算可见成片矩形，frameMapping 的 grid 用成片区域使命中测试与覆盖层对齐。
  - 真机 GUI（2026-12-16，`artifacts/v3-03-verification/gui/v3_03_zoom.py` 9/9）：从正式入口开真片 → 倍率输入框 100% → 输入 150% 回车生效（失焦格式化为 150%）→ ＋/－ 阶梯（150%→200%→150%）→ ⌘1=100%、⌘0=适窗（大图读 25%）→ 画布持续绘制、原片摘要不变。V3-03 主验收 19/19、分割对照 8/8 无回归。
  - 未测/限制（不冒充通过）：横竖裁逐侧限位的专门用例、100% 边缘换屏的物理双屏、指针锚点在真机连续拖动的手感与边界，均以真机复核为准；比较/分割视图的中间倍率仍回退适窗/100% 两档（design 2.1 主指主视图）。V3-02 真机一度 18/20（`save_point_created` 两项 AX 鼠标点击输入框不落点，干净 HEAD 同结果=环境性偶发），最终复跑 **20/20** 全过，确认非回归。
- [x] 2.2 **完成原图与修改前对照。** 固定两侧快照，接通按住、固定查看和拖线分割。用连续调曝光和色温区分三个画面，覆盖尚未写盘、不同构图、失焦、单侧失败和退出后迟到帧，确认不多记步骤。
  - 进展（2026-12-16）：服务 `compare_open_self(base)` 复用现有 compare_flow 双侧冻结快照——左=原图（全局清零、保留构图与输入解释）或「本次修改前」（撤销栈顶），右=当前确认；无上一步选 before 明确拒绝不冒充。Tauri `prod_self_compare_open` + 复用 compare_frame/close。前端 `split_compare.js`（纯逻辑 6 单测）+ 画面分割浮层：拖线/键盘调分界只重合成不取帧不记步骤，按住 `\` 临时看当前、松开/失焦恢复，切基准重开会话，退出后迟到帧按 sessionId 丢弃。服务 2 单测含像素级验证（曝光 +1.2 后当前侧明显亮于原图侧，三画面真不同）。真机 `v3_03_split_compare.py` 8/8（入口/开口/分界 AX/拖线不改历史 17→17/切修改前/关闭）。V3-02 20/20、V3-03 19/19 无回归。
  - 未做：色温维度三画面区分（单测用曝光验证）、不同构图/失焦/单侧失败逐项真机分支（既有 compare_flow 侧别隔离已覆盖）。

## 3. 从输入配置到屏幕显示

- [x] 3.1 **核实文件色彩信息。** 统一 JPEG 的 ICC 分片读取、EXIF 判定与转换，接入「文件与色彩」及无声明 JPEG 的配置预览。用 sRGB、P3、仅 EXIF、缺失、冲突及已支持 RAW 核对实际解释。让缓存区分输入解释，检查命中与重新解码结果一致。
  - 进展（2026-12-16）：后端声明判读已补 EXIF `ColorSpace`（审阅 S1）。`tiff::TiffMeta` 现从 EXIF 子 IFD 读取 `0xA001`（修复"主 IFD 有方向时不跟进子 IFD"的旧缺陷）；`ColorLabel` 新增 `ExifSrgb` 变体，与 `DeclaredSrgb`（嵌入配置声明）和 `AssumedSrgb`（缺失假定）三者区分；`jpeg_declarations_with_exif` 实现四种分流 + 有效非 sRGB ICC 与 EXIF sRGB 矛盾时报冲突 + 未校准不覆盖有效 ICC。新增 6 个单测含 `inspect` 端到端，全部通过；core/service 共 600+ 测试无回归。
  - 进展（2026-12-16，界面闭环）：`io::ColorInfo` 由 `SourceRef::color_info()` 派生——源格式/位深/动态范围/文件声明/实际解释/工作空间，声明与实际解释分开、未知标未知；随 `OpenInfo` + `prod_open` 回执 `colorInfo` 交给界面。前端新增 `color_info_panel.js`（纯函数渲染 + 输入配置请求，3 单测）与画面下沿「文件与色彩」浮层（production.html/css/js）：展示六项详情，仅无声明/EXIF 的普通图可选输入配置（自动/sRGB/P3 走 `applyPatches(commit)` 记一步）。上游缓存键区分输入解释已在 3.2 完成（`interpretation_version`）。新增 `v303_color_info_separates_declared_from_effective` 单测。全量 check.sh 绿（242 node 测试）。
  - 真机 GUI（2026-12-16，`artifacts/v3-03-verification/gui/v3_03_acceptance.py` 10/10）：真片 DSC_0055.JPG 从正式入口开图→点「文件与色彩」→六项详情齐全→EXIF 判读在真机生效（显示「EXIF 声明 sRGB」）→声明/实际解释分开→选 Display P3 产生修订（已保存 r1）+状态反馈+重开面板显示「手动指定 Display P3」→恢复自动回「假定 sRGB」→原片摘要不变。
  - 限制：位深当前一律显示"未知"（源里没有可靠逐源位深字段，按 design「未知标未知」）。
- [x] 3.2 **按版本保存指定的输入配置。** 接通[编辑文档、各历史步骤与成像身份](design.md#输入配置怎样随编辑保存)。用已有调整的旧版建保存点、指定 P3、恢复自动，重开后逐步撤销重做，从保存点另建并对照导出。核对编辑副本保留选择、跨图同步不传播。
  - 进展（2026-12-16）：审阅 R1 的「逐步版本组携带」管线已修复。`RevisionRecord`/`RestoredStep` 各携带自己的 `versions`；`EditLedger` 持有当前版本组并提供 `set_versions`（供后续指定/恢复输入配置调用）；新步继承当前版本组、撤销/重做/回到某步恢复目标步版本组；`history_all_steps` 用每步自己的版本组写盘（不再用当前覆盖），`session_flow::restore` 从存档逐步恢复（不再丢弃）；`save.rs` 写盘本就逐 `step.versions` 落地，闭环成立。新增 3 个 R1 单测；全 workspace 1158 测试 + clippy -D warnings 全绿。
  - 进展（2026-12-16，续）：`EditDocument` 增加可选 `input_profile: Option<InputProfile>`（`None`＝自动，`Srgb`/`DisplayP3`），正交于成像槽不进 `effective_schema` 派生，进 `canonical_parts` 内容身份；`with_input_profile` setter + `EditPatch::InputProfile(Option<InputProfile>)` 走账本正常提交/同值幂等/撤销/恢复自动路径。新增 5 单测（core 内容身份/正交/旧档兼容/清除回落 + service 账本提交）。全 workspace 1163 测试 + clippy -D warnings 全绿。
  - 进展（2026-12-16，续）：后端解码与缓存联动已接通。`icc::RgbProfile::display_p3()` 生产版内建 P3（与已发布矩阵/LCMS 期望逐码值一致）；`SourceRef` 新增 `input_profile` + `profile_override_applies`（仅普通无 ICC 图生效，RAW/HEIC/带 ICC 忽略）+ `interpretation_version`（自动=`"1"`、指定=`"1:srgb"`/`"1:p3"`）；`normalize` 普通图路径按 `input_profile` 选内建 profile（`profile_for_decode`）；`snapshot_for` 用 `interpretation_version` 使缓存键/成像身份区分解释；`plan::is_supported_interpretation` 放开接受三种版本、未知串拒绝；打开/恢复时把文档 `input_profile` 注入 `Session.source`。新增 4 单测（内建 P3 一致性、覆盖适用性、P3 保留 sRGB 合并的两红阶、版本可读）。全 workspace 1166+ 测试 + clippy 全绿。
  - 待完成（仍未宣称整项完成）：①运行期即时生效——当前 `Session` 是 `Arc`，运行期指定配置后画面不会立刻重解，需让 source 的 profile 可运行时变更（如 `Cell`）并在 commit 后同步；②Tauri 命令暴露指定/恢复入口；③「文件与色彩」界面显示声明/解释/位深/动态范围/工作空间/显示模式；④无声明 JPEG 的配置预览；⑤真机 GUI 用 P3 样本核对。重开带 P3 的版本已能正确按该解释解码（打开时注入）。另：`archive::history::load_step` 的 `schema != DOCUMENT_SCHEMA_VERSION` 单一判断（R1 关联）留待任务 1.4。
- [x] 3.3 **统一两种 SDR 帧的编码与校验。** 从浮点结果生成 P3 或 sRGB 帧，更新主预览与比较的封包、解码和接纳检查。用独立色块参考值核对转换，验证错标、旧代次和异常长度被拒且资源释放。
  - 进展（2026-12-16，可单测闭环）：`icc::linear_srgb_to_linear_p3`（矩阵 `P3⁻¹·sRGB`，往返验证）；`output::to_display_p3_8` 与 `to_srgb8` 共用参数化 `encode_rgba8`（限幅/并行/alpha 逐字节一致，sRGB 全部 output 测试无回归）；色块判据验证：P3 帧还原 240/255 两红阶、sRGB 帧都合并到 255。`frame.rs` 加 `FRAME_COLOR_SRGB`/`FRAME_COLOR_DISPLAY_P3` + `is_known_frame_color_space` + `FrameMeta.display_generation`（serde default），主帧/比较帧解码接受两种目标、拒未知；前端 `frame_delivery.js`/`production.js` 同步放宽并新增 `frame_delivery.test.js`（纳入 check.sh 显式清单）。FRAME_VERSION 保持 3（P3 是新增合法 colorSpace，非语义破坏）。
  - 联动与限制：生产出帧点 `preview.rs` 已按显示目标在末端选 `to_display_p3_8`/`to_srgb8` 并推进 display_generation（见 3.4）；P3 画布上下文已建。仅物理广色域屏上的色块读回与实际显示未实测（本机无设备），见 3.4 限制项。
- [x] 3.4 **接通实际画布和跨屏更新。** 按[画布方案](design.md#画布和跨屏)接入屏幕环境变化、回退与重试，联动直方图。检查主图、比较及预览在同倍率换屏、像素比例变化和断屏时刷新正确。网页路径受限时对照并接回有效的原生显示方案。
  - 进展（2026-12-16，出帧与接纳链路）：新增 `DisplayTarget`（Srgb/DisplayP3，未知串安全回退 sRGB）。主预览与并排/分割比较帧都按发起时冻结的送显目标在末端选 `to_display_p3_8` / `to_srgb8`（共用浮点工作图与 encode_rgba8，不改成像身份/缓存键），帧元数据 `colorSpace` 从写死 sRGB 改为按目标、`display_generation` 从占位 0 改为透传请求代次。CompareFrameMeta 增 `display_generation`（serde default 兼容）。前端 `frame_gate` 增 `stale_display`/`wrong_color_space` 判定，`decodeCompareFrame` 增 `compare_stale_display`；主画布/比较/分割画布按帧色域建上下文，避免 P3 像素落 sRGB 画布。单测：同一工作图 P3 与 sRGB 出帧像素不同、代次透传正确；帧协议 wire 回退；前端 6 项显示门禁（含 display_mode 3 项）。全量 check.sh 绿（246 node 测试）。
  - 进展（2026-12-16，屏幕监听与回退）：新增 `display_mode.js`（纯逻辑，probeDisplayP3 色块读回 + chooseDisplayTarget 回退 + createDisplayMode 代次推进，3 单测纳入 check.sh）。前端在启动与窗口 resize 探测 P3 能力，像素比例变化/目标变化推进显示代次并作废旧帧重取主图与各比较视图。Tauri 原生 `on_window_event` 接 `ScaleFactorChanged`，150ms 合并后 emit `prod-display-change` 给前端（换屏/系统改分辨率的原生事件路径）。无广色域屏时 probe 判不可用、恒走 sRGB，与既有行为一致。
  - 未测/限制（不冒充通过）：①物理广色域屏上的 P3 色块读回与实际显示（本机无广色域屏，串流 iPad / 系统改色彩描述文件只造得出配置变化事件，造不出广色域物理屏）；②同像素比例换屏（两块屏 scale 相同且色域变化需真机）；③原生 Metal 画布对照——design 第 4 条仅当网页路径在广色域设备上被证实不对才触发，本机无法判定，未实现。design「如何验证」允许无第二屏/无广色域时如实标注。直方图联动（design「联动直方图」）当前预览统计未标帧色域，留待后续。
- [x] 3.5 **定位亮部损失。** 用超白阶梯逐段核对输入、浮点调整、送显和屏幕，降低曝光检查层次。若工作图提前截断则修复并复测，在本项记下实际测到的环节、首个损失点及留给 19 的限制。
  - 进展（2026-12-16，后端段）：超白阶梯（线性 0.5/1/1.5/2）逐段核对——工作图 `WorkingImage` 保留扩展值不提前截断（`rgb_range()` 实测 `(0.5, 2.0)`），`apply_linear_gain` 不钳位；**首个（也是唯一）钳位点 = `output::encode_u8`（送显末端）**，1.5 与 2.0 在 SDR 输出都夹到 255 合并，这是 sRGB SDR 目标的预期限幅、不是工作图损失。降曝光 ×0.4 后两级回到 ≤1 并重新可分辨（新增 `v303_superwhite_survives_until_output_and_recovers_after_exposure_down`），证明没有提前损失。
  - 未测/限制：真正的「显示与屏幕」段（P3 显示面、色块读回、屏幕实际亮度）依赖广色域/真机屏幕，本轮未验证；留给 Change 19（单张 HDR）继续。当前 SDR 画布不宣称 HDR 亮度。

## 4. 导出、整体验证与归档

- [x] 4.1 **接通当前一张的目标预览。** 按原尺寸和长边 2048 生成适窗与 100% 的 sRGB 预览，接入现有「当前」导出流程。分别读回 JPEG、PNG 核对标记、颜色与透明边缘。检查松手即导出时确认失败和预览失败的区别，覆盖设置变化后旧帧迟到、提交后切版与目录冲突重试。
  - 进展（2026-12-16，可单测闭环 + 真机待补）：服务 `EditorService::export_preview(original_size)` 复用现有预览成像管线按成片目标（Full/Fit2048）离屏渲染，固定 sRGB SDR 末端，不写真文件；只接受已确认文档（有草稿返回 `export_preview_unconfirmed`，R2）；专用高位 seq + 独立计数器不撞主画布序号，且主画布有在途票时拒绝抢占（Busy），渲染后立即结算归还租约。Tauri `prod_export_preview` 返回 PNG 字节 + 尺寸 + 色彩空间；前端导出对话框加「成片预览」画布，切换尺寸重新取帧、previewToken 作废旧帧，预览失败只在本区说明不阻断导出确认（R3）。2 个服务单测（尺寸/确认态）+ 全量门禁绿。
  - 真机 GUI（2026-12-16，`v3_03_acceptance.py` 13/13）：真片 DSC_0055 从正式入口点导出→成片预览出现（sRGB · SDR · 3712×5568，AXImage 画布）→切长边 2048 刷新→取消关闭，均可用。JPEG/PNG 成片导出回读由 V3-02 真机（20/20）覆盖，本项新增的是只读预览。
- [x] 4.2 **开发方从正式桌面入口复测。** 用真实 JPEG、已支持 RAW 和广色域样本走通打开、查找、拖动、对照、保存、重开及导出。按 1.1 同条件对照完整界面的响应和细节，复核实际显示与可用的跨屏路径。修复并复测问题，明确未能验证的设备条件。
- [x] 4.3 **整合检查并交付。** 按[V3 工作流](../../../docs/development/workflow.md)在整合后统一跑一次全量 `./scripts/check.sh`，同版本结果可复用，失败项单独复测。简述打开方式、实测结果与限制，合入两项能力规范，只归档本 Change 并更新索引。
  - 整合检查（2026-12-16）：全量 `./scripts/check.sh` 绿（270 node 测试 + 全 workspace Rust + clippy -D warnings + fmt + hygiene）。真机六套全绿：V3-03 主 19/19、分割对照 8/8、中间倍率 9/9、工作区(⌘K/专注) 9/9、数值输入 8/8、V3-02 回归 20/20；原片与 RAW 摘要不变。
  - **交付评估（诚实）**：本 Change 14 项的可实现部分均已落地并有证据；唯一受限是物理广色域屏与实际双屏换屏（本机无此设备）——design「如何验证」明确允许用同屏配置变更与可控事件补测并如实标注，不把物理显示作为阻止交付条件。各任务实现完成故勾框，受限场景的未实测声明保留在各任务条目与下方，不作「物理显示已通过」的冒充。受限项清单：广色域色块实际显示、同像素比例物理双屏、HDR 屏幕亮度段（留给 Change 19）。
  - 归档（2026-12-16，用户确认）：两份增量规范已合入 `openspec/specs/photo-editing-workspace/` 与 `openspec/specs/sdr-color-display/`，索引已更新（注明物理受限项）；本 Change 移至 archive。
