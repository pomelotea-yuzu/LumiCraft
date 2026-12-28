# FIX10 · 工程可靠性与源码拆分任务

全部任务由本 Change 交付。分段可以独立提交和复测。跨段依赖按设计中的共享身份、已核验输入和发布状态接线。落地前由独立审阅者检查提案，收尾由开发者从正常入口验收。

## 会话、保存与历史

- [x] 1. 为确认写入、历史、排版、导出和文件发布准备可控时序和故障夹具。保留正式装配调用点，使用隔离数据根，复用已有测试与可授权样片。
- [x] 2. 在服务确认点原子校验档库、照片、版本、激活、基线及对象，生成对应意图回执和保存票。把普通树写入、添层、重连、旧栈转换、换底、范围和手势纳入；验证重复确认、丢回执、切图切版、同一图连续写入与无关草稿并存。
- [x] 3. 在修图会话统一开图、换版和确认头的回执接纳。复现高修订先于低修订、同激活首存回填、旧请求在切换后返回，核对状态、历史、同步与出票实际使用的新身份。
- [x] 4. 修复保存队列过期票覆盖待写、确认状态回退和失败证据丢失。用旧票晚入队、新票在途、失败后重试、断开再开、跨版本及档库维护竞争验证。实际备份持有与权威确认头一致的保存切片。
- [x] 5. 将回到历史、建立和删除保存点、历史投影绑定原版本与步骤；刚确认即可按一致身份建立保存点。区分真实空表和读失败。验证切图、同号步骤、保存点读取失败与撤销。
- [x] 6. 历史按新增步骤和栈位置持久化，从可达位置读回。测长会话写入量与重开，核对旧档、损坏孤立行、损坏可达行、保存点保留、GC 与撤销重做。

## 图层编辑、依赖与成片

- [x] 7. 固定图层操作次序、作用对象和最终回执。用重命名期间改透明度、松手立刻改选、两次添层、导入时重连和跨版迟到验证最终文档、历史步数与重开。
- [x] 8. 修正主图区分、编组、解组、锁定祖先、剪贴和同父背景关联。覆盖非连续选择、变换、显隐、附加片、修改关联和跨组移动，比较实际层序、输出像素与一次撤销。
- [x] 9. 换底草稿按照片、版本、确认修订、主体、背景及范围绑定；只有呈现的最新有效候选可以采用。接通本机主体候选与主动光色匹配，验证切图换版、退出、最新候选失败、阴影背景检查、取消、按项匹配和丢回执。
- [x] 10. 让旧栈转换显式消费原裁切覆盖。修正小图与正式求值的有效依赖、范围网格、内缩与重链接，验证不同画幅素材、嵌套组、转目标和半透明边缘。缺件阻塞并给出节点级诊断，无关隐藏层缺件不影响成片。
- [x] 11. 核对根、组内及层内调整、改变目标和范围、旧图层修复记录和普通修复入口。使用相同输入验证预览、整幅、分带和区域结果及撤销。
- [x] 12. 接通从确切保存版本渲染固定画面；受管素材与画面对象按完整身份原子发布，兼容旧格式。覆盖同画面不同来源、像素相同但宽高与解释不同、并发导入、写入中断、替换、缓存清理、冷开和仅从完整备份恢复。
- [x] 13. 使用同一已确认的配方和依赖装配出片。验证不透明 JPEG 作为源图，因位移、隐藏或蒙版得到透明的 8 位／16 位 PNG，回读 alpha 和像素，覆盖原票重试。验证编组、改层序、改版、非活动源网格、缺件补回、迁移和旧票的在办、重试及冷启动结果。单列同摘要不同源、票带令牌但查不到、冻结来源与当前修订不同的回归。

## 完整备份、恢复、发布和项目重连

- [x] 14. 修正保存点复合键连接，以真实文档和外部依赖类型遍历版本、历史、保存点、排版、同步撤回前态和序列化冻结票。测试只在单一入口可达的对象、受管文件、旧快照、缺件和损坏记录。
- [x] 15. 统一备份清单、去重搬运和恢复重绑。同字节两张原片只复制一次包内像素，恢复保留两个独立照片路径和身份。使用真实库核对版本、编辑、标记、项目成员、精选、组图及原票重试。仅从恢复库、移除旧原片路径，验证照片冻结票、排版框／票的预检和实际求值及同步撤回仍取各自的来源。
- [x] 16. 贯通创建记录、目标卷暂存、发布、补回执、轮换和完整核验。走手动／自动、跨卷目标、缺快照、载荷损坏、中断和重复操作，核对旧库、源目录与现有文件。
- [x] 17. 让发布成功、日志待核对、终态持久化失败及可再运行状态准确可见。验证文件已发布但终态写失败、重启、迁移授权、换目录、授权迁移后在新目标已发布但终态失败并再次重启、结算记录缺失和目标已变化，确认已发布的原文件不会重复写入。
- [x] 18. 让项目重连预检和提交共享规则及结果。复测混合匹配、缺摘要、同名异内容、跨卷、冲突和取消；逐条显示实际迁移项、仍需核验项及失败原因。

## 输入、排版、调度和性能

- [x] 19. 消除图片探测、元数据和受管素材的预算空档。验证尺寸和解码顺序、上下界、截断输入、大元数据、预算拒绝、持有期和释放，保留现有格式和坏文件提示。
- [x] 20. 最近工作、工作区、组图及图层小图用真实额度调度，取消结算所有等待者，按代与身份去重；缩略图复用核验输入。测反复换区、关窗、来自旧代的迟到回执、文件移动、I/O 次数、状态与实际峰值并发。
- [x] 21. 修复排版画框取景和实际 alpha、旋转翻转的圆角描边，修复零值、取消误采用、选框变化、原地点击、回执失败、重排提前变更确认文档。从当前排版入口走查文档操作和代表性画框的只读像素检查，用不同画幅和透明 PNG 对比实际检查画面、成片及重开。
- [x] 22. CLI 验证省略、合法、非法、超范围、多余参数、非有限 EV 及 `--help`、`version --json`，核对退出码、内容和失败路径没有产出。
- [x] 23. 修复全屏缓冲、未活动节点的占用和分带重算。沿原真实 RAW/JPEG 负载追踪显影、成像、回读、IPC、呈现与补清，修复可复现积压。对照适窗、100%、自定、低预算和并行出片的延迟、实际呈现帧、应用帧、整幅求值次数与峰值，记录 TCC 等限制及完成的替代测量。

## 分层拆分

- [x] 24. 在本任务页按基线盘点登记每个大文件的原路径、职责、迁入模块、验证入口和保留理由。独立识别行数较少但仍跨多职责的模块及超长入口函数，并按下面功能落点拆分。
- [x] 25. 建立薄桌面入口与显式启动／销毁装配。迁启动、首页、最近工作、窗口菜单、偏好、任务、备份、退出与跨工作区导航，测启动失败和销毁后重建。
- [x] 26. 拆选片与比较、修图会话、画布、观察和事件分发，移交开图回执、相同手势的持续归属及切图清场。删除原共享中枢中的相应状态、事件和过渡接线。
- [x] 27. 继续拆人像、风格、修复、局部、图层、光色、构图与模糊等大工具；每个工具持有候选、面板、监听和取消清理。同步与单图调整分开，出片与排版各自管理文档、票据和观察状态。
- [x] 28. 拆正式 HTML 和 CSS 的壳与工作区，保留入口文件、样式优先级和原生资源。同步迁样例、旧比较、同步、区域逻辑、诊断、版本会话和 Swift helper 的归属、编译与测试。
- [x] 29. 将 Rust 服务根和 Tauri 生产根收为模块、服务构造和命令装配。继续拆存档、备份恢复与迁移、同步、手势、预览对照、出片、排版、生成流程和预设命令，减少跨模块状态透传并验证现有外部调用。
- [x] 30. 按设计拆 Core 执行与计划、文档、创意算子、几何与其他成像大文件，以及 IO 探测、解码、RAW、输出和 Metal 原生桥。核对 CPU/GPU/整幅/分带/区域像素、旧配方、原生链接和资源生命周期。
- [x] 31. 按行为拆大测试、归位功能夹具，显式隔离仅测试的服务入口。移除依赖 `production.js` 文本位置的断言，验证正式 ESM 图、正式 UI 操作、实际 Tauri 契约和库内副作用。
- [x] 32. 用与基线相同的场域走完整仓复盘。检查每个大文件迁出的职责、拆后模块、循环依赖和正式可达性，用同口径复扫新文件，核对真实状态归属、Rust 模块可见性、原生桥构建输入和保留大文件的单一职责，继续切分仍可分离的组件。核对正式 `production.js` 只启动应用，服务根没有回流业务实现。

## 验证与归档

- [x] 33. 保留 Intel macOS 与 Gitee 门禁，在 Apple Silicon 正式候选上核对随包工具、启动和 RAW／Metal 代表用例。条件测试记录运行、跳过和未验证。
- [x] 34. 同一候选从正常入口走通开图、切片切版、预览、手势确认、撤销重做、保存冷开、换底、跨组、排版、备份与仅从副本恢复、实际成片。补走窄窗、断网重开、手柄拖动边缘对齐和旧栈转换。使用不同片和真实 RAW/JPEG 核对叠加性能及像素；双人 RAW 两版联测先核对可用样片；缺真实双人 RAW 时分别跑真实 RAW 和双人样片，真实场景单列未验证。
- [x] 35. 整合后统一运行一次 `./scripts/check.sh`，按失败项定向修复复测。记录候选提交、实际结果和受限项，合并能力规范，将本 Change 归档并更新索引。

## 基线大文件逐件盘点

以下是设计所用基线的 104 个千行以上文件。分组标题为路径前缀。实施时在对应项补职责、迁入位置、验证入口和剩余理由，再将复扫发现的其他多职责文件一并登记。

### `apps/desktop/src/`

- `production.js` · 13,095 行
- `develop/portrait_workspace.ts` · 5,284 行
- `export/export_controller.ts` · 3,522 行
- `culling/curation_workspace.js` · 2,950 行
- `production.html` · 2,570 行
- `production.css` · 2,397 行
- `develop/adjustment_actions.js` · 2,206 行
- `develop/style_controller.ts` · 2,204 行
- `develop/photo_blur_controller.ts` · 1,619 行
- `develop/layer_tree_panel.ts` · 1,458 行
- `culling/photo_set_view.ts` · 1,417 行
- `develop/layer_tree_controller.ts` · 1,237 行

### `apps/desktop/src-tauri/`

- `src/production/presets.rs` · 1,997 行
- `src/production/edit.rs` · 1,493 行
- `src/production.rs` · 1,435 行
- `src/production/recent.rs` · 1,216 行
- `src/production/portrait.rs` · 1,193 行
- `src/lib.rs` · 1,184 行
- `src/production/tests.rs` · 1,057 行

### `apps/desktop/tests/`

- `develop/portrait_workspace.test.js` · 2,239 行

### `crates/lumicraft-core/`

- `src/exec.rs` · 3,910 行
- `src/creative_style.rs` · 3,811 行
- `src/exec/tests.rs` · 3,344 行
- `src/plan.rs` · 2,497 行
- `src/document.rs` · 2,484 行
- `src/document/tests.rs` · 1,903 行
- `src/photo_layout.rs` · 1,828 行
- `src/local.rs` · 1,774 行
- `src/manual_mask.rs` · 1,767 行
- `src/geometry.rs` · 1,663 行
- `src/plan/tests.rs` · 1,648 行
- `src/plan/recipe.rs` · 1,584 行
- `src/tiles.rs` · 1,544 行
- `src/neighborhood.rs` · 1,508 行
- `src/sampled_repair/eval.rs` · 1,496 行
- `src/plan/target.rs` · 1,472 行
- `src/photo_blur_ops.rs` · 1,393 行
- `src/portrait_features.rs` · 1,388 行
- `src/layer_composition_eval.rs` · 1,358 行
- `src/layer_composition.rs` · 1,299 行
- `src/lut.rs` · 1,243 行
- `src/generative.rs` · 1,233 行
- `src/composition.rs` · 1,216 行
- `src/photo_blur.rs` · 1,206 行
- `src/refine.rs` · 1,072 行
- `src/refine_field.rs` · 1,008 行
- `src/layout_eval.rs` · 1,007 行
- `src/portrait.rs` · 1,007 行

### `crates/lumicraft-io/`

- `src/decode.rs` · 1,595 行
- `src/output.rs` · 1,476 行
- `src/raw/apple.rs` · 1,455 行
- `src/icc.rs` · 1,055 行

### `crates/lumicraft-service/`

- `src/lib.rs` · 8,312 行
- `tests/bundle_restore.rs` · 3,984 行
- `src/preview_metal.rs` · 3,309 行
- `src/sync.rs` · 2,817 行
- `tests/color_chain_metal.rs` · 2,665 行
- `preview_metal_bridge.m` · 2,616 行
- `src/backup/bundle/restore.rs` · 2,354 行
- `src/generative_flow.rs` · 2,275 行
- `src/archive.rs` · 2,128 行
- `src/backup/bundle/migration.rs` · 2,065 行
- `src/layout_flow.rs` · 2,019 行
- `src/gesture/tests.rs` · 1,875 行
- `src/compare_flow.rs` · 1,831 行
- `src/gesture.rs` · 1,818 行
- `src/tests.rs` · 1,810 行
- `src/sync/mask_plan.rs` · 1,668 行
- `src/export_exec.rs` · 1,662 行
- `src/export_queue.rs` · 1,621 行
- `src/depth.rs` · 1,611 行
- `src/export_preflight.rs` · 1,602 行
- `src/batch_export/accept.rs` · 1,571 行
- `tests/photo_set_v409.rs` · 1,541 行
- `src/archive/curation.rs` · 1,524 行
- `src/curation_flow.rs` · 1,504 行
- `tests/warp_end_to_end.rs` · 1,373 行
- `src/photo_set_flow.rs` · 1,362 行
- `src/archive/tests.rs` · 1,349 行
- `src/preview_flow.rs` · 1,339 行
- `src/session_flow.rs` · 1,322 行
- `src/archive/variants.rs` · 1,308 行
- `src/generative_package.rs` · 1,262 行
- `src/auto_mask.rs` · 1,254 行
- `src/layout_export_flow.rs` · 1,252 行
- `src/portrait_range.rs` · 1,230 行
- `src/archive/batch_ops.rs` · 1,215 行
- `src/manual_mask_range.rs` · 1,207 行
- `src/patch.rs` · 1,199 行
- `src/shaping_support.rs` · 1,177 行
- `src/person.rs` · 1,166 行
- `tests/edit_session.rs` · 1,155 行
- `src/portrait_features.rs` · 1,153 行
- `src/culling/rules.rs` · 1,148 行
- `src/batch_export.rs` · 1,131 行
- `tests/portrait_compare_scope.rs` · 1,104 行
- `src/portrait_coverage.rs` · 1,101 行
- `src/archive/layout.rs` · 1,092 行
- `src/preview.rs` · 1,090 行
- `src/warp.rs` · 1,087 行
- `src/skin.rs` · 1,084 行
- `tests/portrait_legacy_and_isolation.rs` · 1,066 行
- `src/save.rs` · 1,045 行
- `tests/person_selection.rs` · 1,031 行

### 盘点登记（任务 24）
职责按基线现状登记；迁入模块为任务 25–32 的落点；验证入口为对应正式测试或命令（前端用正式构建后的 `node --test build/check/tests/**/*.test.js`，Rust 按 crate 测试）；保留理由“—”表示迁出后原路径仅留薄模块声明或转发。

#### `apps/desktop/src/`

| 原路径 | 职责 | 迁入模块 | 验证入口 | 保留理由 |
| --- | --- | --- | --- | --- |
| `apps/desktop/src/production.js` | 启动、全局状态、事件接线、各工具面板与工作区导航的单一中枢 | `startDesktop` 薄入口 + `shell/` 启动/导航、`culling/`、`develop/`、`export/`、`layout/` | `npm run build:frontend` + `node --test build/check/tests/**/*.test.js` + 任务34 走查 | 仅留薄入口装配 |
| `apps/desktop/src/develop/portrait_workspace.ts` | 人像工作区状态、人物与部位选择、各精修工具、快速精修、覆盖层与命令 | `develop/portrait/{workspace,people,parts,tools,quick,overlay,commands}` | `apps/desktop/tests/develop/portrait_workspace.test.js` 分布到各子模块 + 任务34 | — |
| `apps/desktop/src/export/export_controller.ts` | 出片范围选择、核对、目标规格、冻结接纳、进度与恢复 | `export/{scope,review,target,acceptance,progress,recovery}` | `apps/desktop/tests/export/*.test.js` + 任务34 | — |
| `apps/desktop/src/culling/curation_workspace.js` | 选片工作区生命周期、网格/照片带、选取、比较、导航与缩略图接线 | `culling/{workspace,grid,selection,compare,navigation,loader}` | `apps/desktop/tests/culling/*.test.js` + 任务34 | — |
| `apps/desktop/src/production.html` | 桌面壳、各工作区与工具控件模板 | 壳容器保留入口，控制台模板拆到 `develop/`、`culling/`、`export/`、`layout/` 并确定性装配 | 正式构建产物清单 + UI 操作与任务34 | 保留 `production.html` 正式入口（仅装配引用） |
| `apps/desktop/src/production.css` | 基础主题、壳与各工作区样式 | 拆为基础主题、壳、选片、修图、出片、排版样式并在现有构建中按原级联顺序装配 | 前后样式快照/原生可达性检查 + 任务34 | 保留 `production.css` 正式入口（仅装配引用） |
| `apps/desktop/src/develop/adjustment_actions.js` | 调整面板动作、参数提交、请求接纳与撤销协调 | 按基础光色/曲线/细节等工具拆入 `develop/adjustment/*` 与各自工具控制器 | `apps/desktop/tests/develop/*adjust*.test.js` + 任务34 | — |
| `apps/desktop/src/develop/style_controller.ts` | 风格面板、按项预检/合并、采用与导入/LUT 交互 | `develop/style/{state,panel,preflight,import,commands}` | `apps/desktop/tests/develop/style*.test.js` + 任务34 | — |
| `apps/desktop/src/develop/photo_blur_controller.ts` | 景深与动态模糊面板、候选、保护范围与手势 | `develop/blur/{state,panel,candidate,gesture,commands}` | `apps/desktop/tests/develop/*blur*.test.js` + 任务34 | — |
| `apps/desktop/src/develop/layer_tree_panel.ts` | 图层树面板 DOM、行/属性编辑、缩略图与面板事件 | `develop/layers/{panel,row,properties,thumbs}` | `apps/desktop/tests/develop/layer_tree_panel.test.js` + 任务34 | — |
| `apps/desktop/src/culling/photo_set_view.ts` | 命名组图视图、分页、卡片/拖拽、快速布局与成员展示 | `culling/photo_set/{view,layout,pagination,members}` | `apps/desktop/tests/culling/photo_set*.test.js` + 任务34 | — |
| `apps/desktop/src/develop/layer_tree_controller.ts` | 图层树文档操作、增删改/编组/剪贴/换底、拖放与确认命令 | `develop/layers/{document,mutations,dnd,commands,relink}` | `apps/desktop/tests/develop/layer_tree_controller.test.js` + 任务34 | — |

#### `apps/desktop/src-tauri/`

| 原路径 | 职责 | 迁入模块 | 验证入口 | 保留理由 |
| --- | --- | --- | --- | --- |
| `apps/desktop/src-tauri/src/production/presets.rs` | 预设/LUT 导入导出、转换、持久化与 IPC 命令 | `production/presets/{contracts,import,export,store,commands}` | `cargo test -p lumicraft-desktop-proto` + 预设/导入集成测试 | 公开 wire 字段保留 |
| `apps/desktop/src-tauri/src/production/edit.rs` | 编辑参数/命令 wire、补丁转换与命令入口 | `production/edit/{contracts,mapping,commands}` | `cargo test -p lumicraft-desktop-proto` + 任务34 | 公开 wire 字段保留 |
| `apps/desktop/src-tauri/src/production.rs` | 生产运行态装配、命令注册、启动/桥接辅助 | `production/{mod,app_state,registry,commands}`（收为命令装配与基础类型） | `cargo test -p lumicraft-desktop-proto` + 启动检查 | 保留模块根与装配 |
| `apps/desktop/src-tauri/src/production/recent.rs` | 最近工作状态、记录、缩略图与 IPC 契约 | `production/recent/{contracts,service,store}` | `cargo test -p lumicraft-desktop-proto` + 任务34 | 公开 wire 字段保留 |
| `apps/desktop/src-tauri/src/production/portrait.rs` | 人像识别/范围/精修相关 IPC 命令与会话 | `production/portrait/{contracts,commands,flow}` | `cargo test -p lumicraft-desktop-proto` + 任务34 | 公开 wire 字段保留 |
| `apps/desktop/src-tauri/src/lib.rs` | Tauri 构建器、`run` 684 行入口、插件与命令注册 | `lib.rs` 薄启动 + `production::run`/命令注册分组 | `cargo test -p lumicraft-desktop-proto` + 启动/销毁检查 | 仅留薄入口 |
| `apps/desktop/src-tauri/src/production/tests.rs` | 生产 IPC/命令行为集成测试合集 | 按预设、编辑、画布、最近、人物、排版命令分测试模块 | `cargo test -p lumicraft-desktop-proto` | 行为测试保留 |

#### `apps/desktop/tests/`

| 原路径 | 职责 | 迁入模块 | 验证入口 | 保留理由 |
| --- | --- | --- | --- | --- |
| `apps/desktop/tests/develop/portrait_workspace.test.js` | 人像工作区 UI/会话/工具/手势行为测试 | `apps/desktop/tests/develop/portrait/{session,tools,cross_person,gesture}.test.js` + 共享夹具 | `node --test build/check/tests/develop/portrait/*.test.js` | 行为测试保留 |

#### `crates/lumicraft-core/`

| 原路径 | 职责 | 迁入模块 | 验证入口 | 保留理由 |
| --- | --- | --- | --- | --- |
| `crates/lumicraft-core/src/exec.rs` | CPU 参考执行、目标分派、分带/区域、构图/镜头/模糊/生成式执行 | `exec/{mod,dispatch,target,bands,region,composition,lens,photo_blur,generative,metrics}` | `cargo test -p lumicraft-core --lib exec` + 像素/分带/区域对照 | 公开执行入口保留 |
| `crates/lumicraft-core/src/creative_style.rs` | 创意风格文档、校验、身份与各效果族像素求值 | `creative_style/{mod,model,validate,identity,effects/*,eval}` | 创意风格单测 + CPU/GPU 矩阵 | — |
| `crates/lumicraft-core/src/exec/tests.rs` | 执行器行为测试合集 | `exec/tests/{targets,bands,region,composition,lens,blur,generative}.rs` | `cargo test -p lumicraft-core --lib exec` | 行为测试保留 |
| `crates/lumicraft-core/src/plan.rs` | 渲染计划模型、步骤、身份、编译与访问器 | `plan/{mod,steps,compile,identity,accessor}` | `cargo test -p lumicraft-core --lib plan` + plan_id 兼容 | 公开计划类型保留 |
| `crates/lumicraft-core/src/document.rs` | 编辑文档 schema、校验、字段操作、版本迁移与序列化 | `document/{mod,schema,validate,ops,migration,serde}` | `cargo test -p lumicraft-core --lib document` + 旧档读写 | 文档 schema/公开类型保留 |
| `crates/lumicraft-core/src/document/tests.rs` | 文档 schema/校验/迁移/序列化/操作测试 | 按领域拆 `document/tests/*.rs` | `cargo test -p lumicraft-core --lib document` | 行为测试保留 |
| `crates/lumicraft-core/src/photo_layout.rs` | 排版作品模型、校验、模板清理与身份 | `photo_layout/{mod,model,validate,template,identity}` | 排版单测 + `fix10_layout_inspect` | 公开文档类型保留 |
| `crates/lumicraft-core/src/local.rs` | 局部选区几何/参数/权重/画笔索引 | `local/{mod,model,geometry,weights,brush}` | `cargo test -p lumicraft-core --lib local` | 公开参数类型保留 |
| `crates/lumicraft-core/src/manual_mask.rs` | 手工蒙版模型、校验、变换与笔迹 | `manual_mask/{mod,model,validate,transform}` | 蒙版单测/服务集成 | 公开文档段保留 |
| `crates/lumicraft-core/src/geometry.rs` | 坐标层、画幅几何、构图/裁剪与变换 | `geometry/{mod,coords,framing,crop,transform}` | 几何/计划/排版单测 | 公开几何类型保留 |
| `crates/lumicraft-core/src/plan/tests.rs` | 计划编译/身份/目标/步骤/解析测试 | `plan/tests/{compile,identity,target,steps,resolve}.rs` | `cargo test -p lumicraft-core --lib plan` | 行为测试保留 |
| `crates/lumicraft-core/src/plan/recipe.rs` | 目标无关配方编译（`of_with_ranges` 641 行入口）与绑定收纳 | `recipe/{mod,common,bindings,steps}`，拆长入口 | `cargo test -p lumicraft-core --lib plan` + 计划身份对照 | 公开配方访问器保留 |
| `crates/lumicraft-core/src/tiles.rs` | 块网格、输入足迹、依赖与工作键 | `tiles/{mod,grid,footprint,deps,key}` | 块拼接/区域测试 | — |
| `crates/lumicraft-core/src/neighborhood.rs` | 邻域算子（清晰度/纹理/去雾/降噪/锐化等） | `neighborhood/{mod,box,detail,denoise,sharpen}` | `cargo test -p lumicraft-core --lib neighborhood` + 边界矩阵 | — |
| `crates/lumicraft-core/src/sampled_repair/eval.rs` | 采样修复求值器（源网格几何/供体/羽化） | `sampled_repair/{eval,geometry,donor}` | 修复单测 + 服务修复集成 | 公开算子入口保留 |
| `crates/lumicraft-core/src/plan/target.rs` | 目标执行计划、GPU 颜色链/前缀/适窗快路判据 | `plan/{target,color_chain,prefix,fit}`，拆 `color_chain`/`source_prefix_plan` 长函数 | CPU/GPU 颜色链对照 + `fix10_export` | 公开计划判据保留 |
| `crates/lumicraft-core/src/photo_blur_ops.rs` | 景深/动态模糊算子与工作格求值 | `photo_blur/{ops,dof,motion,grid}` | `cargo test -p lumicraft-core --lib photo_blur` | 公开算子入口保留 |
| `crates/lumicraft-core/src/portrait_features.rs` | 逐人五官/妆容等精修文档段模型、校验与引用 | `portrait/features/{model,validate}` | 人像/五官单测 | 公开文档段保留 |
| `crates/lumicraft-core/src/layer_composition_eval.rs` | 图层树流式求值、缓冲估算与效果合成 | `layer_composition/{tree_eval,work_estimate,ops_eval}` | `cargo test -p lumicraft-core --lib layer_composition_` + 导出/预览对照 | 公开求值入口保留 |
| `crates/lumicraft-core/src/layer_composition.rs` | 图层树模型、严格校验、身份与旧平铺栈转换 | `layer_composition/{model,validate,identity,migrate}` | 图层单测 + `fix10_dependencies` | 旧栈转换保留 |
| `crates/lumicraft-core/src/lut.rs` | LUT 解析/校验/解释与插值算子 | `lut/{mod,model,parse,ops}` | LUT 单测 + GPU/CPU 对照 | 公开 LUT 类型保留 |
| `crates/lumicraft-core/src/generative.rs` | 生成段模型、补片、扩图与放置依据 | `generative/{mod,model,patch,expansion}` | 生成式单测/集成 | 公开文档段保留 |
| `crates/lumicraft-core/src/composition.rs` | 旧平铺合成栈模型与求值 | `composition/{mod,model,ops}`；旧栈兼容路径保留到迁移完成 | 旧栈回归/像素对照 | 兼容旧配方保留 |
| `crates/lumicraft-core/src/photo_blur.rs` | 景深/动态模糊文档段、参数校验与身份 | `photo_blur/{model,validate,identity}` | 模糊单测 + 重开对照 | 公开文档段保留 |
| `crates/lumicraft-core/src/refine.rs` | 形变精修文档数据模型 | `refine/{mod,model,validate}` | 形变单测 | 公开文档段保留 |
| `crates/lumicraft-core/src/refine_field.rs` | 形变场映射/求值接口 | `refine/{field,mapping}` | 形变场单测 | 公开接口保留 |
| `crates/lumicraft-core/src/layout_eval.rs` | 排版画布渲染、采样、画框与边框合成 | `layout/{eval,sampling,frame}` | `fix10_layout_inspect` + 排版单测 | 公开排版求值入口保留 |
| `crates/lumicraft-core/src/portrait.rs` | 逐人精修文档数据模型与校验 | `portrait/{mod,model,validate}` | 人像单测/集成 | 公开文档段保留 |

#### `crates/lumicraft-io/`

| 原路径 | 职责 | 迁入模块 | 验证入口 | 保留理由 |
| --- | --- | --- | --- | --- |
| `crates/lumicraft-io/src/decode.rs` | 输入探测/元数据、PNG/JPEG/TIFF 解码与规范化工作图 | `decode/{mod,probe,png,jpeg,tiff,normalize}` | `cargo test -p lumicraft-io` + 坏文件/预算矩阵 | 公开解码入口保留 |
| `crates/lumicraft-io/src/output.rs` | 输出变换、规格、编码与发布接口 | `output/{mod,transform,encode,publish}` | 输出/读回集成测试 | 公开编码入口保留 |
| `crates/lumicraft-io/src/raw/apple.rs` | CIRAWFilter RAW 显影适配器、区域/尺度请求与参数校验 | `raw/{mod,apple,develop,region}` | RAW 显影/读回测试 + 平台适配核对 | 平台适配保留 |
| `crates/lumicraft-io/src/icc.rs` | ICC 解析、分类、校验与线性色域转换 | `icc/{mod,parse,transform,validate}` | 色彩声明/ICC 单测 | — |

#### `crates/lumicraft-service/`

| 原路径 | 职责 | 迁入模块 | 验证入口 | 保留理由 |
| --- | --- | --- | --- | --- |
| `crates/lumicraft-service/src/lib.rs` | 服务状态、会话/预览/出片/预算/存档/备份等业务实现与公开类型 | `service/{mod,state,construction}` + 各领域模块（`session_flow` 等）；根只留公开类型/转发 | `cargo test -p lumicraft-service`（各集成/单元）+ 任务35 `check.sh` | 保留模块根与公开 API |
| `crates/lumicraft-service/tests/bundle_restore.rs` | 备份包恢复、重绑、迁移与外部服务隔离测试 | `tests/bundle_restore/{publish,rebind,migration,external}.rs` | `cargo test -p lumicraft-service --test bundle_restore` | 行为测试保留 |
| `crates/lumicraft-service/src/preview_metal.rs` | Metal GPU 预览上下文、颜色链缓冲、RAW 预览与回读/缓存 | `preview_metal/{mod,device,chain,raw,upload,readback}` | `color_chain_metal`/GPU 预算与对比测试 | 平台/GPU 适配保留 |
| `crates/lumicraft-service/src/sync.rs` | 同步目标准备、执行、事务提交与撤回 | `sync/{mod,targets,prepare,execute,undo}` | 同步/撤回集成测试 | — |
| `crates/lumicraft-service/tests/color_chain_metal.rs` | GPU 颜色链与 CPU 算子逐项对照、手势候选一致性测试 | `tests/color_chain_metal/{chain,gesture,fixtures}.rs` | `cargo test -p lumicraft-service --test color_chain_metal` | 行为测试保留 |
| `crates/lumicraft-service/preview_metal_bridge.m` | Objective-C Metal/CoreImage 桥：设备资源、管线、执行与回读 | `native/preview_metal/{ffi,device,pipeline,execute,readback}.m`，按源清单编译 | 原生链接/GPU 对照 + 构建脚本检查 | 平台 FFI 保留 |
| `crates/lumicraft-service/src/backup/bundle/restore.rs` | 备份恢复预检、暂存、核验、装配、发布与回滚 | `backup/bundle/restore/{mod,verify,assemble,publish}` | `bundle_restore`/`fix10_bundle_roundtrip` | — |
| `crates/lumicraft-service/src/generative_flow.rs` | 生成式配置/凭据、请求发送、结果接收与流程编排 | `generative/{mod,config,credential,request,receive,flow}` | 生成式集成/隔离测试 | 外部服务边界保留 |
| `crates/lumicraft-service/src/archive.rs` | SQLite 档库 schema、编辑/排版记录与事务 | `archive/{mod,schema,edit_records,layout_records,queue_tables,lock}` | `archive::tests`/重开与版本测试 | 公开存档 API 保留 |
| `crates/lumicraft-service/src/backup/bundle/migration.rs` | 迁移状态/授权、计划、目标确认与执行 | `backup/bundle/migration/{mod,state,plan,confirm,execute}` | 迁移/恢复集成测试 | — |
| `crates/lumicraft-service/src/layout_flow.rs` | 排版作品生命周期、提交、视图与历史 | `layout/{mod,works,history,view,template}` | 排版流/重开/出片测试 | — |
| `crates/lumicraft-service/src/gesture/tests.rs` | 手势注册/草稿/补丁/历史测试 | `gesture/tests/{registry,draft,patch,history}.rs` | `cargo test -p lumicraft-service --lib gesture` | 行为测试保留 |
| `crates/lumicraft-service/src/compare_flow.rs` | 对照/比较会话、两侧意图与帧交付 | `compare/{mod,state,flow,wire}` | 比较/范围集成测试 | — |
| `crates/lumicraft-service/src/gesture.rs` | 手势注册、草稿、补丁应用（`apply_patch` 342 行）与不可变修订 | `gesture/{mod,registry,draft,patch,history}`，拆 `apply_patch` | 手势单测/集成测试 | 公开服务入口保留 |
| `crates/lumicraft-service/src/tests.rs` | 服务单元测试根集合 | 按服务模块拆至各模块 `tests` 或 `tests/unit/*` | `cargo test -p lumicraft-service --lib` | 行为测试保留 |
| `crates/lumicraft-service/src/sync/mask_plan.rs` | 同步逐版本蒙版预览、候选匹配与确认写入计划 | `sync/mask/{plan,preview,apply}` | 同步/蒙版集成测试 | — |
| `crates/lumicraft-service/src/export_exec.rs` | 单张/批量出片执行、分带编码、发布与冻结追踪 | `export/{exec,bands,encode,publish}` | `fix10_export` + 导出/读回测试 | 公开服务入口保留 |
| `crates/lumicraft-service/src/export_queue.rs` | 持久出片队列、票恢复、续跑与重试 | `export/queue/{mod,records,resume,retry}` | 队列续跑/重启集成测试 | — |
| `crates/lumicraft-service/src/depth.rs` | 深度栅格、候选/确认与景深深度对象 | `depth/{mod,estimate,candidate,confirm,wire}` | 景深/工作格/重开测试 | — |
| `crates/lumicraft-service/src/export_preflight.rs` | 出片确认清单、逐行预览与目标预检 | `export/{preflight,review,row_preview}` | `fix10_export`/批量预检测试 | — |
| `crates/lumicraft-service/src/batch_export/accept.rs` | 批量导出范围展开、冻结与清单票接纳（多个长入口） | `batch_export/{accept,scope,manifest,plan}`，拆长入口 | 批量导出/重跑测试 | — |
| `crates/lumicraft-service/tests/photo_set_v409.rs` | 命名组图创建/排序/导出/交接集成测试 | `tests/photo_set/{create,order,export,handoff}.rs` | `cargo test -p lumicraft-service --test photo_set_v409` | 行为测试保留 |
| `crates/lumicraft-service/src/archive/curation.rs` | 选片/组图/标记与配对存档记录 | `archive/{curation,photo_set,marks}` | 选片/组图存档测试 | 公开存档 API 保留 |
| `crates/lumicraft-service/src/curation_flow.rs` | 选片标记投影/应用与工作区流程 | `curation/{mod,marks,projection,apply}` | 选片集成测试 | 公开服务入口保留 |
| `crates/lumicraft-service/tests/warp_end_to_end.rs` | 形变端到端几何/蒙版/持久化/导出测试 | `tests/warp/{geometry,mask,persist,export}.rs` | `cargo test -p lumicraft-service --test warp_end_to_end` | 行为测试保留 |
| `crates/lumicraft-service/src/photo_set_flow.rs` | 命名组图生命周期、候选预览与出片交接 | `photo_set/{mod,flow,preview,handoff}` | `photo_set_v409`/缩略图预算测试 | — |
| `crates/lumicraft-service/src/archive/tests.rs` | 档库 schema/编辑/排版/队列/迁移测试 | 按域拆 `archive/tests/*.rs` | `cargo test -p lumicraft-service --lib archive` | 行为测试保留 |
| `crates/lumicraft-service/src/preview_flow.rs` | 预览身份/请求接纳、已发布视图、执行与 EDR 交付 | `preview/{mod,request,published,execute}` | 预览/预算/手势候选测试 | 公开预览 API 保留 |
| `crates/lumicraft-service/src/session_flow.rs` | 打开/激活会话、候选接纳与缩略图源读取 | `session/{mod,open,activate,candidate,thumbnail}` | 会话/缩略图集成测试 | 公开会话 API 保留 |
| `crates/lumicraft-service/src/archive/variants.rs` | 版本/修订、保存点与历史存档记录 | `archive/{variants,history,versions}` | 版本/历史/重开测试 | 公开存档 API 保留 |
| `crates/lumicraft-service/src/generative_package.rs` | 生成蒙版冻结、发送包与票绑定 | `generative/{package,freeze,inspect}` | 生成式冻结/快照测试 | — |
| `crates/lumicraft-service/src/auto_mask.rs` | 自动蒙版候选、生成/确认与方案附件 | `masks/{auto,candidate,confirm}` | 自动蒙版/范围集成测试 | — |
| `crates/lumicraft-service/src/layout_export_flow.rs` | 排版出片票、素材装配、分带编码与只读画面检查 | `layout/{export,assets,inspect}` | `fix10_layout_inspect`/排版本地出片测试 | 公开排版出片入口保留 |
| `crates/lumicraft-service/src/portrait_range.rs` | 逐人范围/人物边界暂存、覆盖与采用阶段 | `portrait/{range,person_range,candidate,stage}` | `portrait_compare_scope`/范围测试 | — |
| `crates/lumicraft-service/src/archive/batch_ops.rs` | 冻结批次/队列行与迁移证据存档操作（摘要唯一查找） | `archive/{queue_rows,migration_records,lookup}` | 队列/迁移/恢复测试 | 公开存档 API 保留 |
| `crates/lumicraft-service/src/manual_mask_range.rs` | 手工蒙版范围候选/确认事务与历史 | `masks/{manual_range,candidate,confirm}` | 范围/撤销/预算测试 | — |
| `crates/lumicraft-service/src/patch.rs` | 补丁/局部修补数据模型与操作 | `patch/{mod,geometry,ops}` | 修补/局部集成测试 | 公开数据模型保留 |
| `crates/lumicraft-service/src/shaping_support.rs` | 形变部位标定、几何支持与候选辅助 | `portrait/shaping/{support,calibrate}` | 形变/范围测试 | — |
| `crates/lumicraft-service/src/person.rs` | 人物检测/选择/确认与平台代理边界 | `portrait/{person,select,confirm}` | `person_selection`/人物集成测试 | 平台适配边界保留 |
| `crates/lumicraft-service/tests/edit_session.rs` | 单张编辑会话/保存/重开/撤销端到端测试 | `tests/edit_session/{open_edit,save,reopen,undo}.rs` | `cargo test -p lumicraft-service --test edit_session` | 行为测试保留 |
| `crates/lumicraft-service/src/portrait_features.rs` | 逐人五官/妆容服务候选、建议与确认 | `portrait/features/{service,candidate,wire}` | 五官/人像集成测试 | 公开服务入口保留 |
| `crates/lumicraft-service/src/culling/rules.rs` | 选片规则常量/版本与分类 | `culling/{rules,classify}` | 选片规则测试 | 规则版本常量保留 |
| `crates/lumicraft-service/src/batch_export.rs` | 批量导出请求/范围/结果与票编排 | `batch_export/{mod,request,outcome}` | 批量导出集成测试 | 公开批量导出类型保留 |
| `crates/lumicraft-service/tests/portrait_compare_scope.rs` | 人像比较/范围投影集成测试（`setup`/长场景） | `tests/portrait/{compare,scope,projection}.rs` + 共享夹具 | `cargo test -p lumicraft-service --test portrait_compare_scope` | 行为测试保留 |
| `crates/lumicraft-service/src/portrait_coverage.rs` | 有效覆盖计算、修正重算与连线/呈现投影 | `portrait/{coverage,recompute,wire}` | 覆盖/呈现测试 | — |
| `crates/lumicraft-service/src/archive/layout.rs` | 排版作品/修订存档表操作 | `archive/layout/{records,works,revisions}` | 排版/恢复测试 | 公开存档 API 保留 |
| `crates/lumicraft-service/src/preview.rs` | 预览状态机、在途/待处理槽位与交付状态 | `preview/{mod,state,machine}` | 预览调度单测/集成 | 公开预览类型保留 |
| `crates/lumicraft-service/src/warp.rs` | 形变附件装配、确认、几何与阶段 | `warp/{mod,geometry,confirm}` | `warp_end_to_end`/`fix10_dependencies` | 公开服务入口保留 |
| `crates/lumicraft-service/src/skin.rs` | 皮肤检测、派生、确认与附件 | `skin/{mod,derive,confirm}` | 皮肤/人像集成测试 | 公开服务入口保留 |
| `crates/lumicraft-service/tests/portrait_legacy_and_isolation.rs` | 旧人像/供体/隔离继续/切版测试 | `tests/portrait/{legacy,donor,isolation}.rs` | `cargo test -p lumicraft-service --test portrait_legacy_and_isolation` | 行为测试保留 |
| `crates/lumicraft-service/src/save.rs` | 保存队列、状态、后台保存与恢复 | `save/{mod,queue,worker,recovery}` | 保存/恢复/重开测试 | 公开保存 API 保留 |
| `crates/lumicraft-service/tests/person_selection.rs` | 人物选择/覆盖/隔离测试 | `tests/person/{selection,overlay,isolation}.rs` | `cargo test -p lumicraft-service --test person_selection` | 行为测试保留 |

#### 复扫新增千行以上文件（基线后增长，按同口径登记）

| 原路径 | 当前行数 | 职责 | 迁入模块 | 验证入口 | 保留理由 |
| --- | ---: | --- | --- | --- | --- |
| `crates/lumicraft-service/src/backup/bundle/manifest.rs` | 2,087 | 备份清单构建、依赖收集、校验与类型化项目 | `backup/bundle/manifest/{mod,collect,validate,entries}` | 备份/恢复集成测试 | 公开清单类型保留 |
| `apps/desktop/tests/develop/layer_tree_panel.test.js` | 1,509 | 图层面板/行属性/缩略图交互测试 | `apps/desktop/tests/develop/layers/{panel,rows,thumbs}.test.js` | `node --test build/check/tests/develop/layers/*.test.js` | 行为测试保留 |
| `crates/lumicraft-service/tests/fix10_export.rs` | 1,435 | FIX10 出片/冻结/分带/依赖回归测试 | `tests/fix10_export/{export,tickets,bands,dependencies}.rs` | `cargo test -p lumicraft-service --test fix10_export` | 行为测试保留 |
| `crates/lumicraft-service/src/layer_tree.rs` | 1,431 | 图层树输入解析/素材装配/冻结绑定/工作租约 | `layer_tree/{mod,resolve,freeze,budget,assets}` | 图层/导出/缩略图集成测试 | 公开服务入口保留 |
| `crates/lumicraft-service/src/background_candidate.rs` | 1,054 | 背景换底候选估计、匹配、采用与 wire 投影 | `masks/background/{mod,estimate,candidate,wire}` | 换底/背景集成测试 | 公开服务入口保留 |
| `apps/desktop/tests/develop/layer_tree_controller.test.js` | 1,024 | 图层树控制器/编组/剪贴/换底交互测试 | `apps/desktop/tests/develop/layers/controller*.test.js` | `node --test build/check/tests/develop/layers/*.test.js` | 行为测试保留 |
| `apps/desktop/src-tauri/src/production/layout.rs` | 1,021 | 排版命令契约、作品/画框/素材/只读检查 | `production/layout/{contracts,commands,inspect}` | `cargo test -p lumicraft-desktop-proto` + 排版集成 | 公开 wire 字段保留 |
| `apps/desktop/src-tauri/src/production/preview.rs` | 1,002 | 构图/视口/预览命令 wire、运行器与阻塞入口 | `production/preview/{contracts,commands,runner}` | `cargo test -p lumicraft-desktop-proto` + 预览预算测试 | 公开 wire 字段保留 |

#### 行数较少但跨多职责的模块（实施时按此边界迁移）

| 原路径 | 行数 | 多职责现状 | 迁入模块 | 验证入口 |
| --- | ---: | --- | --- | --- |
| `apps/desktop/src/layout/layout_panel.js` | 849 | 文档克隆/命令构造、面板 DOM 状态、画框检查混合 | `layout/{document_commands,panel,inspect}` | `apps/desktop/tests/layout/layout_panel.test.js` + `fix10_layout_inspect` |
| `apps/desktop/src/layout/layout_canvas_view.js` | 149 | 画布渲染、临时文档回滚、指针提交接线 | `layout/{canvas_view,gesture_binding}` | `layout_canvas_view.test.js` + 任务34 |
| `apps/desktop/src/layout/layout_canvas_gesture.js` | 158 | 手势几何状态机、层序命令与文档变换 | `layout/{gesture_state,frame_commands}` | `layout_canvas_gesture.test.js` |
| `apps/desktop/src/develop/local_repair_modes.ts` | 575 | 局部与修复两种模式的模式状态、标签和动作接线 | `develop/local/{modes,panel}` + `develop/repair/{modes,panel}` | `local_repair_modes.test.js` + 任务34 |
| `apps/desktop/src/shared/overlay_renderer.js` | 703 | 多工具覆盖层绘制与几何/笔迹共用绘制混合 | `shared/overlay/{primitives,mask,portrait,repair,blur}` | 覆盖层/工具前端测试 + 任务34 |
| `apps/desktop/src/culling/mark_coordinator.ts` | 565 | 标记状态、批量写入协调、撤回与确认 | `culling/marks/{coordinator,api,undo}` | 选片标记集成测试 |
| `apps/desktop/src/shared/sync_entry.ts` | 330 | 同步目标范围与选中对象投影 | `sync/{entry,targets}` | 同步前端/服务集成测试 |
| `apps/desktop/src/shared/sync_confirm.ts` | 334 | 同步确认窗来源身份、方案选择与请求构造 | `sync/{confirm,request}` | 同步确认测试 |
| `apps/desktop/src/shared/sync_projects.ts` | 273 | 分组项目勾选、折叠态与请求键投影 | `sync/{projects,selection}` | 同步确认测试 |
| `apps/desktop/src/develop/diagnostics_view.ts` | 309 | 诊断包解码/校验、警示叠层与图例投影 | `develop/diagnostics/{decode,overlay,legend}` | 诊断/选片测试 |
| `apps/desktop/src/shell/recent_work.ts` | 394 | 最近卡片投影、格式化、主操作与 loader 接线 | `shell/recent/{cards,format,actions}` | 最近工作前端测试 |
| `apps/desktop/src/shell/version_workspace.js` | 312 | 方案条、另存、切换、并排比较与版本会话接线 | `develop/session/{versions,workspace}` | 版本/历史集成测试 |
| `apps/desktop/src/shell/migration_controller.js` | 361 | 迁移状态、原因标签与批量进度展示 | `shell/migration/{state,labels,progress}` | 迁移/恢复集成测试 |
| `crates/lumicraft-service/src/backup/bundle/provenance.rs` | 627 | 恢复归属模型、跨卷发布裁决、序列化与落盘 | `backup/provenance/{model,decide,store}` | 备份恢复/卷归属测试 |
| `crates/lumicraft-service/src/export_manifest.rs` | 866 | 只读清单、范围/照片集投影、摘要与持久化 | `export/manifest/{mod,scope,known,store}` | 批量出片清单测试 |
| `crates/lumicraft-service/src/export_finish.rs` | 327 | 输出冻结/校验、最终化、HDR 目标与剪切提示 | `export/finish/{freeze,finish,clipping}` | 导出/读回测试 |
| `crates/lumicraft-service/src/style_preflight.rs` | 853 | 风格按项预检、参数合并与 LUT 合并 | `style/{preflight,merge_effective,merge_lut}` | 风格预检/导入测试 |
| `crates/lumicraft-service/src/layout_assets.rs` | 329 | 排版素材引用装配与蒙版素材装配 | `layout/assets/{source,masks}` | `fix10_layout_inspect` + 排版本地出片 |
| `crates/lumicraft-service/src/archive/project.rs` | 789 | 文件夹项目 CRUD、定位绑定、迁移重定位与组图成员 | `archive/{project,relocate}` | 项目重连/迁移测试 |
| `crates/lumicraft-core/src/layout_ops.rs` | 616 | 画框一步编辑、前景变换、待放栏与换片操作 | `layout/ops/{frame,foreground,pending}` | 排版单测 + 只读画面检查 |
| `crates/lumicraft-io/src/declarations.rs` | 780 | PNG/JPEG/iCCP 色彩声明分流、压缩限额与 ICC 校验分类 | `decode/declarations/{png,jpeg,icc}` | IO 声明/损坏文件测试 |

#### 超长入口函数（≥150 行；拆分时随所属模块迁出并拆短）

| 文件::函数 | 行数 | 拆分落点 |
| --- | ---: | --- |
| `apps/desktop/src/production.js::wireLayoutPanel` | 385 | 拆入 `layout/` 面板/命令接线，生产入口只调用 |
| `apps/desktop/src/production.js::adoptOpenInfo` | 220 | 拆入 `develop/session/` 开图采纳与通知分发 |
| `apps/desktop/src/production.js::refreshPanel` | 194 | 拆入工具面板刷新分发 |
| `apps/desktop/src/develop/portrait_workspace.ts::createPortraitWorkspace` | 4,592 | 拆为 `develop/portrait/*` 独立构造与生命周期 |
| `apps/desktop/src/export/export_controller.ts::createExportController` | 3,301 | 拆为 `export/*` 范围/核对/接纳/进度控制器 |
| `apps/desktop/src/culling/curation_workspace.js::createCurationWorkspace` | 2,855 | 拆为 `culling/*` 生命周期/网格/选择/比较/导航 |
| `apps/desktop/src/develop/adjustment_actions.js::createAdjustmentActions` | 2,147 | 拆为调整工具动作与参数提交模块 |
| `apps/desktop/src/develop/style_controller.ts::createStyleController` | 2,117 | 拆为 `develop/style/*` |
| `apps/desktop/src/develop/layer_tree_panel.ts::createLayerTreePanel` | 1,930 | 拆为 `develop/layers/{panel,row,thumbs}` |
| `apps/desktop/src/develop/photo_blur_controller.ts::createPhotoBlurController` | 1,315 | 拆为 `develop/blur/*` |
| `apps/desktop/src/culling/photo_set_view.ts::createPhotoSetView` | 1,225 | 拆为 `culling/photo_set/*` |
| `apps/desktop/src/develop/layer_tree_controller.ts::createLayerTreeController` | 1,064 | 拆为 `develop/layers/{document,dnd,commands}` |
| `apps/desktop/src/develop/comparison_controller.js::createComparisonController` | 945 | 拆为 `develop/comparison/*`（比较/范围/视图） |
| `apps/desktop/src/develop/canvas_preview.js::createCanvasPreview` | 859 | 拆为画布预览、坐标与覆盖接线 |
| `apps/desktop/src/culling/workspace_view.js::createWorkspaceView` | 858 | 拆为 `culling/{grid,strip,navigation}` |
| `apps/desktop/src/layout/layout_panel.js::createLayoutPanel` | 834 | 拆为排版文档命令与面板视图 |
| `apps/desktop/src/develop/creative_style_controller.ts::createCreativeStyleController` | 829 | 拆为 `develop/style/preflight` 等工具模块 |
| `apps/desktop/src/shell/task_controller.js::createTaskController` | 810 | 拆为任务列表/进度/恢复面板 |
| `apps/desktop/src-tauri/src/lib.rs::run` | 684 | 收为 `production::run` 启动/销毁装配，命令注册分组 |
| `crates/lumicraft-core/src/plan/recipe.rs::of_with_ranges` | 641 | 拆为配方编译公共步骤 + 绑定装配 |
| `crates/lumicraft-service/src/backup/schema.rs::whitelist` | 506 | 拆为按文档类型的白名单表模块 |
| `crates/lumicraft-service/src/batch_export/accept.rs::export_begin_inner` | 478 | 拆为范围展开/冻结/票接纳小函数 |
| `crates/lumicraft-service/src/batch_export/accept.rs::export_begin_with_manifest` | 419 | 拆为清单编译与票写入 |
| `crates/lumicraft-service/src/export_exec.rs::execute_frozen_traced` | 424 | 拆为冻结执行/分带/发布阶段 |
| `crates/lumicraft-service/src/lib.rs::try_interactive_region_candidate` | 388 | 迁至 `preview/render/region` |
| `crates/lumicraft-service/src/portrait_range.rs::adopt_portrait_stage` | 376 | 拆为范围采用阶段与存档提交 |
| `apps/desktop/src-tauri/src/production/preview.rs::prod_preview_blocking` | 373 | 拆为预览运行器/预算/回执辅助 |
| `crates/lumicraft-service/src/gesture.rs::apply_patch` | 342 | 拆为 `gesture/patch` 的应用/校验步骤 |
| `crates/lumicraft-service/src/lib.rs::render_with` | 339 | 迁至 `preview/render` 并拆分派/预算/执行 |
| `crates/lumicraft-service/src/batch_export/accept.rs::export_begin_plan_manifest` | 317 | 拆为计划清单生成/冻结行 |
| `crates/lumicraft-service/src/export_queue.rs::export_continue_frozen` | 305 | 拆为队列续跑/冻结票重建 |
| `crates/lumicraft-service/src/skin.rs::derive_skin` | 324 | 拆为皮肤派生准备/计算/回执 |
| `crates/lumicraft-service/src/lib.rs::try_interactive_fit_candidate` | 266 | 迁至 `preview/render/fit` |
| `crates/lumicraft-service/src/backup/bundle/restore.rs::assemble_restore` | 266 | 拆为恢复装配子阶段 |
| `crates/lumicraft-service/src/sync.rs::prepare_sync_target` | 267 | 拆为同步目标准备步骤 |
| `crates/lumicraft-service/src/preview_flow.rs::request_preview_published_scoped_candidates` | 251 | 拆为已发布视图/候选接纳 |
| `crates/lumicraft-core/src/plan/target.rs::source_prefix_plan` | 253 | 迁至 `plan/prefix` |
| `crates/lumicraft-service/src/manual_mask_range.rs::confirm_range_candidate_inner` | 307 | 拆为范围确认事务阶段 |
| `crates/lumicraft-service/src/curation_flow.rs::curation_apply_marks_seen` | 237 | 拆为标记投影/应用 |
| `crates/lumicraft-service/src/compare_flow.rs::compare_browse_frame` | 237 | 迁至 `compare/frame` |
| `crates/lumicraft-service/src/export_exec.rs::export_inner` | 229 | 迁至 `export/exec` 分阶段 |
| `apps/desktop/src-tauri/src/production/edit.rs::to_patch` | 288 | 拆为 wire→补丁映射 |
| `crates/lumicraft-core/src/plan/target.rs::color_chain` | 225 | 迁至 `plan/color_chain` |
| `crates/lumicraft-core/src/exec.rs::execute_photo_blur_plan` | 215 | 迁至 `exec/photo_blur` |
| `crates/lumicraft-service/src/lib.rs::render_tiled_leased` | 207 | 迁至 `preview/render/tiled` |
| `crates/lumicraft-service/src/style_preflight.rs::merge_light` | 210 | 迁至 `style/merge_effective` |


## 实际结果与限制（2026-12-28）

- 整合后统一 `./scripts/check.sh` 通过：hygiene、`cargo fmt --all -- --check`、workspace `cargo clippy --all-targets -- -D warnings`、全部 Rust 单测/集成测试（含 Metal、RAW、备份、同步、排版检查、图层负载替代探针忽略项未运行）、正式前端构建与 182 份/1223 项 node 测试。
- 本机环境：macOS 27.2.1 arm64（Apple Silicon），rustc 1.99.1。Gitee Go / Intel macOS 门禁配置保留，本轮未在本机执行远端门禁或 Intel 硬件；Apple Silicon 候选包未在本轮重新打包，启动与随包工具走查以构建/测试与既有结构核对替代，正式安装版 GUI 实屏走查/屏幕采集受 macOS TCC 与候选包构建时间限制未完成。
- 真实 RAW/JPEG 图层负载替代测量见 `artifacts/fix10-verification/task23/perf.md`：适窗/区域/自定均只完整求值一次，导出整幅一次+分带复用，低预算在分配前返回稳定预算错误。
- 服务级正常入口覆盖：开图/切片切版/预览/手势确认/撤销重做/保存冷开/换底/跨组/排版只读检查/备份与副本恢复/成片（`fix10_*` 集成测试及全量 Rust 测试）；真实安装版双人 RAW 与实屏帧率/窄窗/断网 GUI 场景尚未验证，按受限项保留。
